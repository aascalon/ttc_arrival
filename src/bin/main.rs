#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types, especially those \
    holding buffers for the duration of a data transfer."
)]

use core::str;

use alloc::{borrow::ToOwned, string::String, vec::Vec};

use esp_alloc as _;

use esp_bootloader_esp_idf::partitions;
use esp_println::{self as _, println};
use defmt::{info, debug};
use esp_backtrace as _;
use embassy_executor::Spawner;
use embassy_net::{
    DhcpConfig, Runner, Stack, StackResources,
    dns::DnsSocket,
    tcp::client::{TcpClient, TcpClientState},
};
use embassy_time::{Duration, Ticker, Timer};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};
use esp_hal::{Blocking, DriverMode, clock::CpuClock, interrupt::software::SoftwareInterruptControl, peripherals, rtc_cntl::sleep, uart::{self, TxError, Uart}};
use esp_hal::rng::Rng;
use esp_hal::peripherals::SHA;
use esp_hal::timer::timg::TimerGroup;
use esp_wifi::wifi::{
    ClientConfiguration, Configuration, WifiController, WifiDevice, WifiEvent, WifiState, ScanConfig
};
use esp_mbedtls::{Tls, TlsReference};
use esp_wifi::{init, EspWifiController};

mod networking;
use networking::*;
mod predictions;
use predictions::{route_predictions};
use reqwless::{client::{HttpClient, TlsConfig}};
use smoltcp::socket::dns::QueryHandle;

const REQUEST_URL: &str = env!("REQUEST_URL");
static SHARED: Channel<CriticalSectionRawMutex, Vec<(String, String)>, 1> = Channel::new();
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
    const MESSAGE: &[u8] = b"test message!";
    let message_bytes = uart.write(&MESSAGE);
    match message_bytes {
        Ok(_) => {
            info!("Sent {} bytes over UART", message_bytes);
        }
        Err(_) => {
            info!("Couldn't send anything over UART");
        }
    }

    
    // let radio_init = esp_radio::init().expect("Failed to initialize Wi-Fi/BLE controller");
    
    
    let net_seed = rng.random() as u64 | ((rng.random() as u64) << 32);
    let tls_seed = rng.random() as u64 | ((rng.random() as u64) << 32);
    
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
    info!("task");
    let mut ticker: Ticker = Ticker::every(Duration::from_secs(60));
    loop {
        let tls_ref: TlsReference = tls.reference();
        info!("Requesting from {}", url);
        let result: Vec<u8> = access_website(stack, &url, tls_ref).await;  
        // println!("Route predictions: {:?}", route_predictions(result));
        SHARED.send(route_predictions(result)).await;

        // for prediction in result { 
            
        // }
        ticker.next().await;
    }
    
}
#[embassy_executor::task]
async fn send_prediction_packet(mut uart: Uart<'static, Blocking>) {
    loop {
        let predictions = SHARED.receive().await;
        for prediction in predictions {
            uart.write(prediction.0.as_bytes());
            uart.write(b"#"); //end of route naeme
            uart.write(prediction.1.as_bytes());
            uart.write(&[0x0A]); // newline to signify the end of a prediction
        }
    }
}