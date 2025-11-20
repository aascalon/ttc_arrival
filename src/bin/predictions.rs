#![no_std]
#![no_main]
extern crate alloc;
use core::fmt::Error;

use alloc::string::{String, ToString};
use alloc::format;

const STOP_TAGS: &str = env!("STOP_TAGS");
const ROUTE_TAGS: &str = env!("ROUTE_TAGS");
const AGENCY: &str = env!("AGENCY");

use alloc::vec::Vec;
fn parse_environment_variable(csv_string: String) -> Vec<String> {
    let split_csv = csv_string.split(',').map(str::to_string).collect();
    split_csv
}

pub fn build_request_url() -> String {
    let mut url: String = String::from("https://webservices.umoiq.com/service/publicJSONFeed?command=predictionsForMultiStops&a=");
    url.push_str(AGENCY);

    let stops: Vec<String> = parse_environment_variable(STOP_TAGS.into());
    let routes: Vec<String> = parse_environment_variable(ROUTE_TAGS.into());
    if stops.len() != routes.len() {
        panic!("In a multi-stop query, the number of stop tags must equal the number of route tags");
    }
    else {
        for (index, route) in routes.into_iter().enumerate() {
            let stop_string: String = format!("&stops={}|{}", route, stops[index]);
            url.push_str(&stop_string);
        }
    }
    url
}
