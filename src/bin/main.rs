#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types, especially those \
    holding buffers for the duration of a data transfer."
)]

use alloc::{borrow::ToOwned, string::String, vec::Vec};
use esp_bootloader_esp_idf::partitions;
use esp_println::{self as _, println};
use defmt::info;
use esp_backtrace as _;
use embassy_executor::Spawner;
use embassy_net::{
    DhcpConfig, Runner, Stack, StackResources,
    dns::DnsSocket,
    tcp::client::{TcpClient, TcpClientState},
};
use embassy_time::{Duration, Timer};
use esp_hal::{clock::CpuClock, interrupt::software::SoftwareInterruptControl};
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_wifi::wifi::{
    ClientConfiguration, Configuration, WifiController, WifiDevice, WifiEvent, WifiState, ScanConfig
};
use esp_mbedtls::{Tls, TlsReference};
use esp_wifi::{init, EspWifiController};
use reqwless::{client::{HttpClient, TlsConfig}};

use serde::{Deserialize};

use serde_json::{from_str, Value};
use serde_with::{OneOrMany, serde_as, formats::PreferMany};
use smoltcp::socket::dns::QueryHandle;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MultiStopQuery {
    predictions: Vec<Stop>,
}

#[serde_as]
#[derive(Deserialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
struct Stop {
    route_title: String,

    // some implementation of One or Many needed here 
    #[serde_as(as = "OneOrMany<_, PreferMany>")]
    #[serde(default)]
    
    direction: Vec<Direction>,

    #[serde(default)]
    dir_title_because_no_predictions: Option<String>,
}

#[serde_as]
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Direction {
    #[serde_as(as = "OneOrMany<_, PreferMany>")]
    prediction: Vec<Prediction>,
}
#[derive(Deserialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
struct Prediction {
    #[serde(default)]
    minutes: String,
}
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

const SSID: &str = env!("SSID");
const PASSWORD: &str = env!("PASSWORD");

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

    let mut rng = Rng::new(peripherals.RNG);
    let tls = Tls::new(peripherals.SHA).expect("TLS::new with peripherals.SHA failed");
    let tls = tls.reference();

    let esp_wifi_ctrl = &*mk_static!(
        EspWifiController<'static>,
        init(timg0.timer0, rng.clone()).unwrap()
    );
    info!("Wi-Fi controller initialised");
    let (controller, interfaces) = esp_wifi::wifi::new(&esp_wifi_ctrl, peripherals.WIFI).unwrap();

    let wifi_interface: WifiDevice<'_> = interfaces.sta;

    info!("Embassy initialized!");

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

    spawner.spawn(connection(controller)).ok();
    spawner.spawn(net_task(runner)).ok();

    wait_for_connection(&stack).await;
    let result: String = access_website(stack, tls_seed, tls).await;
    info!("HTTP response {}", result.as_str());
    // let parsed_string: Value = from_str(&result).expect("Couldn't parse rsponse");
    // info!("Minute Prediction (raw version): {}", parsed_string["predictions"][1]["direction"]["prediction"][0]["minutes"].as_str().unwrap());
    
    // let multi_stop:  MultiStopQuery = serde_json::from_str(&result).expect("This should have a parsed JSON");
    
    let mut de = &mut serde_json::Deserializer::from_str(&result);
    let multi_stop: Result<MultiStopQuery, _> = serde_path_to_error::deserialize(de);
    match multi_stop {
        Ok(_) => {
            println!("Prediction: {}", multi_stop.unwrap().predictions[0].direction[0].prediction[0].minutes) 
            }
        Err(e) => {
            let path = e.path();
            println!("JSON parse error at {}: {}", path, e);
            // e.g. "predictions[0].direction.prediction[2].seconds"
        }
    }
    // info!("Parsed data: {:?}", multi_stop);
    loop {}
}

async fn wait_for_connection(stack: &Stack<'_>) {
    info!("Waiting for link to be up");
    loop {
        if stack.is_link_up() {
            break;
        }
        Timer::after(Duration::from_millis(500)).await;
    }

    info!("Waiting to get IP address...");
    loop {
        if let Some(config) = stack.config_v4() {
            info!("Got IP: {}", config.address);
            break;
        }
        Timer::after(Duration::from_millis(500)).await;
    }
}

#[embassy_executor::task]
async fn connection(mut controller: WifiController<'static>) {
    info!("Device capabilities: {:?}", controller.capabilities());
    loop {
        match esp_wifi::wifi::sta_state() {
            WifiState::StaConnected => {
                // wait until we're no longer connected
                controller.wait_for_event(WifiEvent::StaDisconnected).await;
                Timer::after(Duration::from_millis(5000)).await
            }
            _ => {}
        }
        if !matches!(controller.is_started(), Ok(true)) {
            let client_config = ClientConfiguration {
                    ssid: SSID.into(),
                    bssid: None,
                    password: PASSWORD.into(),
                    auth_method: esp_wifi::wifi::AuthMethod::WPA2Personal,
                    channel: None
                };
            controller.set_configuration(&Configuration::Client(client_config)).unwrap();
            info!("Starting wifi");
            controller.start_async().await.unwrap();
            info!("Wifi started!");

            info!("Scan");
            let scan_config = ScanConfig::default();
            let result = controller
                .scan_with_config_async(scan_config)
                .await
                .unwrap();
            for ap in result {
                info!("{:?}", ap);
            }
        }
        info!("About to connect...");

        match controller.connect_async().await {
            Ok(_) => info!("Wifi connected!"),
            Err(e) => {
                info!("Failed to connect to wifi: {:?}", e);
                Timer::after(Duration::from_millis(5000)).await
            }
        }
    }
}

#[embassy_executor::task]
async fn net_task(mut runner: Runner<'static, WifiDevice<'static>>) {
    runner.run().await
}

async fn access_website(stack: Stack<'_>, tls_seed: u64, tls_ref:TlsReference<'_>) -> String {
    info!("Accesssing website...");
    let dns = DnsSocket::new(stack);

    let tcp_state = TcpClientState::<1, 2048, 2048>::new();

    let tcp = TcpClient::new(stack, &tcp_state);

    let tls: TlsConfig<'_, _, _> = TlsConfig::new(
        reqwless::TlsVersion::Tls1_2, 
        reqwless::Certificates {
            ca_chain: reqwless::X509::pem(concat!(include_str!("../../certs/umoiq.pem"),"\0").as_bytes()).ok(), 
            certificate: reqwless::X509::pem(concat!(include_str!("../../certs/cert.pem"),"\0").as_bytes()).ok(), 
            private_key: reqwless::X509::pem(concat!(include_str!("../../certs/key.pem"),"\0").as_bytes()).ok(), //This was the problem!!!!!!
            password: None,
        },
        tls_ref);
    
    // let mut client = HttpClient::new_with_tls(&tcp, &dns, tls);
    let mut client = HttpClient::new_with_tls(&tcp, &dns, tls);
    
    let mut buffer = [0u8; 8192];
    info!("Forming the request!");
    // TODO: form the URL programatcally
    let mut http_req = client
        .request(
            reqwless::request::Method::GET,
            "https://webservices.umoiq.com/service/publicJSONFeed?command=predictionsForMultiStops&a=ttc&stops=501|5899&stops=501|15686&stops=29|14799&stops=29|4031&stops=929|14799&stops=929|4031",
        )
        .await
        .unwrap();
    info!("Sending the request");
    let response = http_req.send(&mut buffer).await.expect("Couldn't get a response");

    info!("Got response");
    let res = response.body().read_to_end().await.unwrap();

    let content = core::str::from_utf8(res).unwrap().to_owned();
    content
}
