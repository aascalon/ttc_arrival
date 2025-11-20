#![no_std]
#![no_main]
use alloc::{borrow::ToOwned, string::String};
use defmt::info;
use embassy_net::{
    DhcpConfig, Runner, Stack, StackResources,
    dns::DnsSocket,
    tcp::client::{TcpClient, TcpClientState},
};
use embassy_time::{Duration, Timer};
use esp_backtrace as _;

use esp_mbedtls::{Tls, TlsReference};

use esp_wifi::wifi::{
    ClientConfiguration, Configuration, WifiController, WifiDevice, WifiEvent, WifiState, ScanConfig
};
use reqwless::{client::{HttpClient, TlsConfig}};
extern crate alloc;
const SSID: &str = env!("SSID");
const PASSWORD: &str = env!("PASSWORD");

pub async fn wait_for_connection(stack: &Stack<'_>) {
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
pub async fn connection(mut controller: WifiController<'static>) {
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
pub async fn net_task(mut runner: Runner<'static, WifiDevice<'static>>) {
    runner.run().await
}

pub async fn access_website(stack: Stack<'_>, tls_seed: u64, tls_ref:TlsReference<'_>) -> String {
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
