#![no_std]
#![no_main]


use alloc::borrow::ToOwned;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::format;
use defmt::info;
use esp_backtrace as _;

use serde::{Deserialize};
use serde_json::{from_str, Value};
use serde_with::{OneOrMany, serde_as, formats::PreferMany};
extern crate alloc;
// use esp_alloc::heap_allocator;
const STOP_TAGS: &str = env!("STOP_TAGS");
const ROUTE_TAGS: &str = env!("ROUTE_TAGS");
const AGENCY: &str = env!("AGENCY");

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
    
    title: String
}
#[derive(Deserialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
struct Prediction {
    #[serde(default)]
    minutes: String,
}



// fn parse_environment_variable(csv_string: String) -> Vec<String> {
//     let split_csv = csv_string.split(',').map(str::to_string).collect();
//     split_csv
// }

// pub fn build_request_url() -> String {
//     let mut url: String = String::from("https://webservices.umoiq.com/service/publicJSONFeed?command=predictionsForMultiStops&a=");
//     url.push_str(AGENCY);

//     let stops: Vec<String> = parse_environment_variable(STOP_TAGS.into());
//     let routes: Vec<String> = parse_environment_variable(ROUTE_TAGS.into());
//     if stops.len() != routes.len() {
//         panic!("In a multi-stop query, the number of stop tags must equal the number of route tags");
//     }
//     else {
//         for (index, route) in routes.into_iter().enumerate() {
//             let stop_string: String = format!("&stops={}|{}", route, stops[index]);
//             url.push_str(&stop_string);
//         }
//     }
//    url
// }

pub fn route_predictions(query_result: Vec<u8>) -> Vec<(String, String)> {
    let mut predictions: Vec<(String, String)> = Vec::new();
    let de = &mut serde_json::Deserializer::from_slice(&query_result);
    let multi_stop: Result<MultiStopQuery, _> = serde_path_to_error::deserialize(de);

    match multi_stop {
        Ok(_) => {
            let multi_stop = multi_stop.unwrap();
            for  stop in multi_stop.predictions.into_iter() {

                let mut route_title = String::new();
                let mut minutes = String::new();
                if let Some(direction_title) = stop.dir_title_because_no_predictions {
                    route_title.push_str(&direction_title);
                    minutes.push(' ');
                }   
                else {
                    route_title.push_str(&(stop.direction[0].title));
                    minutes.push_str(&(stop.direction[0].prediction[0].minutes));
                }
                
                predictions.push((extract_route_title(route_title), minutes))

            }

        }
        Err(e) => {
            let path = e.path();
            panic!("JSON parse error at {}: {}", path, e);
            // e.g. "predictions[0].direction.prediction[2].seconds"
        }
    }
    predictions
}

fn extract_route_title(direction_title: String) -> String { 

    let split_direction: Vec<String> = direction_title.split(' ').map(str::to_string).collect();
    let route_num = &split_direction[2];
    let route_direction = &split_direction[0];
    let route_title = &split_direction[3];
    // First word is the direction
    let route_title: String = format!("{route_num} {route_title} {route_direction}"); 
    route_title
}

