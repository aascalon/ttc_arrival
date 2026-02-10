#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types, especially those \
    holding buffers for the duration of a data transfer."
)]
mod networking; 
mod predictions;
use core::str;

use alloc::{string::String, string::ToString, vec::Vec, format, vec} ;

use esp_alloc as _;

use esp_mbedtls::io::Write;
use esp_println::{self as _};
use defmt::{info};
use esp_backtrace as _;
use embassy_executor::Spawner;
use embassy_net::{
    DhcpConfig,  Stack, StackResources,
};
use embassy_time::{Duration, Ticker, Timer};
use core::cell::RefCell;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::blocking_mutex::Mutex;
use esp_hal::{Blocking, clock::CpuClock,uart::Uart};
use esp_hal::rng::Rng;
use esp_hal::gpio::{Level, Output, OutputConfig, Io};
use esp_hal::timer::timg::TimerGroup;
use esp_wifi::wifi::WifiDevice;
use esp_mbedtls::{Tls, TlsReference};
use esp_wifi::{init, EspWifiController};

use crate::predictions::{route_predictions};
use crate::networking::{connection, net_task, wait_for_connection, access_website};

const REQUEST_URL: &str = env!("REQUEST_URL");
const NUM_PREDICTIONS: u8 = 6;
const FB_CLEAR: &[u8] = b"\xBB";
const DISPLAY_WIDTH: u8 = 128;
const DISPLAY_HEIGHT: u8 = 32;

const PREDS_PER_FRAME: usize = 2;
static PREDICTIONS: Mutex<CriticalSectionRawMutex, RefCell<Vec<(String, String)>>> =
    Mutex::new(RefCell::new(Vec::new()));
// #[panic_handler]
// fn panic(_: &core::panic::PanicInfo) -> ! {
//     loop {}
// }
extern crate alloc;
// This creates a default app-descriptor required by the esp-idf bootloader.
// For more information see: <https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/app_image_format.html#application-description>
esp_bootloader_esp_idf::esp_app_desc!();

// If you are okay with using a nightly compiler, you can use the macro provided by the static_cell crate: https://docs.rs/static_cell/2.1.0/static_cell/macro.make_static.html

macro_rules! mk_static {
    ($t:ty,$val:expr) => {{
        static STATIC_CELL: static_cell::StaticCell<$t> = static_cell::StaticCell::new();
        #[deny(unused_attributes)]
        let x = STATIC_CELL.uninit().write(($val));
        x
    }};
}


#[esp_hal_embassy::main]
async fn main(spawner: Spawner) -> ! {
    // generator version: 1.0.0
    
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);
    // esp_alloc::heap_allocator!(#[ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 160 * 1024);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    use esp_hal::timer::systimer::SystemTimer;
    let systimer = SystemTimer::new(peripherals.SYSTIMER);

    let gpio_config = OutputConfig::default();
    let mut fpga_reset= Output::new(peripherals.GPIO10, Level::High, gpio_config); // active high

    esp_hal_embassy::init(systimer.alarm0);
    info!("Embassy initialized!");
    
    let mut rng = Rng::new(peripherals.RNG);
    
    let esp_wifi_ctrl = &*mk_static!(
        EspWifiController<'static>,
        init(timg0.timer0, rng.clone()).unwrap()
    );
    info!("Wi-Fi controller initialised");
    let (controller, interfaces) = esp_wifi::wifi::new(&esp_wifi_ctrl, peripherals.WIFI).unwrap();

    let wifi_interface: WifiDevice<'_> = interfaces.sta;

    let mut uart = Uart::new(
        peripherals.UART0,
        esp_hal::uart::Config::default()).expect("Couldn't init UART")
        .with_tx(peripherals.GPIO21);
    info!("UART initialised!");
    Timer::after(Duration::from_secs(10)).await;
    // let message_bytes = uart.write(&MESSAGE);
    fpga_reset.set_low();

    
    uart.write(&FB_CLEAR).unwrap();
    uart.flush().unwrap();

    // let radio_init = esp_radio::init().expect("Failed to initialize Wi-Fi/BLE controller");
    
    
    let net_seed = rng.random() as u64 | ((rng.random() as u64) << 32);
    
    let dhcp_config = DhcpConfig::default();
    let config = embassy_net::Config::dhcpv4(dhcp_config);
    
    // Init network stack
    let (stack, runner) = embassy_net::new(
        wifi_interface,
        config,
        mk_static!(StackResources<3>, StackResources::<3>::new()),
        net_seed,
    );
    let tls:  Tls = Tls::new(peripherals.SHA).expect("TLS::new with peripherals.SHA failed");
    let tls: &'static mut Tls<'static> = mk_static!(Tls<'static>, tls);
    let url: &'static str = REQUEST_URL; //build_request_url();

    spawner.spawn(connection(controller)).ok();
    spawner.spawn(net_task(runner)).ok();
    
    wait_for_connection(&stack).await;
    
    
    spawner.spawn(get_predictions(stack, url, tls)).unwrap();
    spawner.spawn(send_prediction_packet(uart)).unwrap();
    loop {
        embassy_time::Timer::after_secs(3600).await;
        
    }
}


#[embassy_executor::task]
async fn get_predictions(stack: Stack<'static>, url: &'static str, tls: &'static mut Tls<'static> ) {
    let mut ticker: Ticker = Ticker::every(Duration::from_secs(60));
    loop {
        let tls_ref: TlsReference = tls.reference();
        info!("Requesting from {}", url);
        let result: Vec<u8> = access_website(stack, &url, tls_ref).await;  
        let new_predictions = route_predictions(result);
        PREDICTIONS.lock(|cell| cell.replace(new_predictions));
        // SHARED.send(route_predictions(result)).await;
 
        // for prediction in result { 
            
        // }
        ticker.next().await;
    }
    
}
#[embassy_executor::task]
async fn send_prediction_packet(mut uart: Uart<'static, Blocking>) {
    let mut ticker: Ticker = Ticker::every(Duration::from_secs(5));
    let mut frame_counter: u8 = 0;
    loop {
        // let predictions = SHARED.receive().await;
        let predictions = PREDICTIONS.lock(|cell| {
            cell.borrow().clone()
        });
        let num_frames = predictions.len() / PREDS_PER_FRAME;
        // let predictions : Vec<(String, String)> = vec![("AAAAAAAAAAAAA".to_string(), "BBBBBBBBBB".to_string())];
        let mut start_y : u8 = 0;
        let mut start_obj_index : u8 = 0;
        let start_frame = frame_counter as usize * PREDS_PER_FRAME ;
        if predictions.is_empty() { 
            ticker.next().await;
            continue;
        }
        uart.write(&FB_CLEAR).unwrap();
        let displayed_predictions : &[(String, String)] = &predictions[start_frame..start_frame + PREDS_PER_FRAME] ;


        for prediction in displayed_predictions {

            let (oam_packet, obj_index)  =  oam_packet_generator(start_obj_index, start_y, prediction.clone());
            uart.write_all(oam_packet.as_slice()).unwrap();
            uart.flush().unwrap();
            start_y += 16;
            start_obj_index += obj_index;
        }
        frame_counter += 1;
        frame_counter %=  num_frames as u8;
        ticker.next().await;
    }
}

fn oam_packet_generator(start_obj_index: u8, start_y : u8, prediction : (String, String)) -> (Vec<u8>, u8) { 
    let mut oam_packet :Vec<u8> = Vec::new();
    let mut obj_index: u8 = start_obj_index;
    let mut y_write_pointer : u8 = start_y;
    let mut x_size : u8;
    let y_size : u8 = 8;
    
    for line in [&prediction.0, &prediction.1] {
        let line_width: u8 = line.as_bytes().iter().map(|b| char_width(&[*b])).sum();
        let mut x_write_pointer : u8 = DISPLAY_WIDTH.saturating_sub(line_width)/2;

        for b in line.as_bytes() {
            oam_packet.push(0xAA);
            oam_packet.push(obj_index);
            let tile_index: u16 = (*b as u16) * 48;
            x_size = char_width(&[*b]);
            // info!("{}", b);
            oam_packet.extend_from_slice(&tile_index.to_be_bytes());
            oam_packet.push(x_write_pointer);
            oam_packet.push(y_write_pointer);
            oam_packet.push(x_size);
            oam_packet.push(y_size);
            x_write_pointer += x_size;
            obj_index += 1;
            
        }
        y_write_pointer += y_size;
    }

    (oam_packet, obj_index)
}

fn char_width(character : &[u8]) -> u8 {
    let width : u8 = match character {
        b"f" | b"h" | b"j" | b"k" =>  5,
        b"I" | b"1" =>  4,
        b"l" =>  3,
        b"i" =>  2,
        _ =>  6,

    };
    width
}