fn main() {
    linker_be_nice();
    println!("cargo:rustc-link-arg=-Tdefmt.x");
    // make sure linkall.x is the last linker script (otherwise might cause problems with flip-link)
    println!("cargo:rustc-link-arg=-Tlinkall.x");
    println!("cargo:rustc-env=REQUEST_URL={}",build_request_url());
}

fn linker_be_nice() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        let kind = &args[1];
        let what = &args[2];

        match kind.as_str() {
            "undefined-symbol" => match what.as_str() {
                "_defmt_timestamp" => {
                    eprintln!();
                    eprintln!(
                        "💡 `defmt` not found - make sure `defmt.x` is added as a linker script and you have included `use defmt_rtt as _;`"
                    );
                    eprintln!();
                }
                "_stack_start" => {
                    eprintln!();
                    eprintln!("💡 Is the linker script `linkall.x` missing?");
                    eprintln!();
                }
                "esp_rtos_initialized" | "esp_rtos_yield_task" | "esp_rtos_task_create" => {
                    eprintln!();
                    eprintln!(
                        "💡 `esp-radio` has no scheduler enabled. Make sure you have initialized `esp-rtos` or provided an external scheduler."
                    );
                    eprintln!();
                }
                "embedded_test_linker_file_not_added_to_rustflags" => {
                    eprintln!();
                    eprintln!(
                        "💡 `embedded-test` not found - make sure `embedded-test.x` is added as a linker script for tests"
                    );
                    eprintln!();
                }
                _ => (),
            },
            // we don't have anything helpful for "missing-lib" yet
            _ => {
                std::process::exit(1);
            }
        }

        std::process::exit(0);
    }

    println!(
        "cargo:rustc-link-arg=--error-handling-script={}",
        std::env::current_exe().unwrap().display()
    );
}
fn parse_environment_variable(csv_string: String) -> Vec<String> {
    let split_csv = csv_string.split(',').map(str::to_string).collect();
    split_csv
}

fn build_request_url() -> String {
    use std::env;
    let agency = env::var("AGENCY").expect("No agency found in environment variables");
    let stop_tags = env::var("STOP_TAGS").expect("No stop tags found in environment variables");
    let route_tags = env::var("ROUTE_TAGS").expect("No route tags found in environment variables");

    let mut url: String = String::from("https://webservices.umoiq.com/service/publicJSONFeed?command=predictionsForMultiStops&a=");
    url.push_str(&agency);

    let stops: Vec<String> = parse_environment_variable(stop_tags.into());
    let routes: Vec<String> = parse_environment_variable(route_tags.into());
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