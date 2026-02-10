use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::format;
use esp_backtrace as _;

use serde::{Deserialize};
use serde_with::{OneOrMany, serde_as, formats::PreferMany};

extern crate alloc;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MultiStopQuery {
    predictions: Vec<Stop>,
}

#[serde_as]
#[derive(Deserialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
struct Stop {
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

// Returns vector of string tuples, where the first element is the route title, and the second is the minutes
pub fn route_predictions(query_result: Vec<u8>) -> Vec<(String, String)> {
    let mut predictions: Vec<(String, String)> = Vec::new();
    // let mut predictions: PredictionPacket; 
    let de = &mut serde_json::Deserializer::from_slice(&query_result);
    let multi_stop: Result<MultiStopQuery, _> = serde_path_to_error::deserialize(de);

    match multi_stop {
        Ok(_) => {
            let multi_stop = multi_stop.unwrap();
            for stop in multi_stop.predictions.into_iter() {

                let mut route_title = String::new();
                let mut minutes = String::new();
                if let Some(direction_title) = stop.dir_title_because_no_predictions {
                    route_title.push_str(&direction_title);
                    minutes.push(' ');
                }   
                else {
                    route_title.push_str(&(stop.direction[0].title));
                    let preds = &stop.direction[0].prediction;
                    // TODO(human): Format `minutes` based on preds.len().
                    match preds.as_slice() {
                        [] => minutes.push_str("No predictions"),
                        [first] => {
                            minutes.push_str(&first.minutes);
                            minutes.push_str("min");

                        },
                        [first, second,..] => {
                            minutes.push_str(&first.minutes);
                            minutes.push_str("min & ");
                            minutes.push_str(&second.minutes);
                            minutes.push_str("min");
                        }
                    }
                    // preds could have 1, 2, or more entries. Each has a `.minutes` field (String).
                    // Handle: 0 preds (defensive), 1 pred, and 2+ preds.
                }
                
                predictions.push((extract_route_title(route_title), minutes))

            }

        }
        Err(e) => {
            let path = e.path();
            panic!("JSON parse error at {}: {}", path, e);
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
    let route_title: String = format!("{route_num}-{route_title} {route_direction}"); 
    route_title
}

