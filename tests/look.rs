//! Asks the simulator that is on what is written in the file of `LOOK`, one thing in each line.
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, fs};

use platform::connections::Connections;
use platform::labs::cml::Cml;
use platform::labs::guest::Guest;
use platform::labs::lab;
use platform::labs::provider::Provider;
use platform::paths::Paths;
use platform::system::keys;
use serde_json::json;

#[test]
#[ignore = "by hand"]
fn look() {
    let folder = PathBuf::from(env::var("CML_DATA").unwrap());
    let paths = Paths::create(&folder.join("app")).unwrap();
    #[cfg(windows)]
    let computer: Arc<dyn Provider> = Arc::new(platform::labs::hyperv::HyperV::default());
    #[cfg(not(windows))]
    let computer: Arc<dyn Provider> = Arc::new(platform::labs::kvm::Kvm::new(&paths));
    let connections = Arc::new(Connections::new(&paths, Box::new(keys::Own)));
    let cml = Cml::new(&paths, connections, vec![computer.clone()]);
    let labs = lab::all(&paths).unwrap();
    let home = labs.iter().find(|lab| lab.is_simulator()).unwrap();
    let place = home.folder(&paths);
    let guest = Guest::new(&*computer, home, &home.machines[0], &place);
    for line in fs::read_to_string(env::var("LOOK").unwrap()).unwrap().lines() {
        let (what, rest) = line.trim().split_once(' ').unwrap_or_default();
        if what.is_empty() {
            continue;
        }
        println!("\n=== {line}");
        match what {
            "GET" | "PUT" => match cml.server().and_then(|server| server.ask(what, rest, None)) {
                Ok(said) => match said.as_str() {
                    Some(text) => println!("{text}"),
                    None => println!("{said:#}"),
                },
                Err(error) => println!("error: {error}"),
            },
            "RUN" => {
                let request = json!({ "do": "run", "command": rest, "timeout": 60 });
                match guest.ask(&request, &[]) {
                    Ok(said) => println!("{}", said["output"].as_str().unwrap_or_default()),
                    Err(error) => println!("error: {error}"),
                }
            }
            // CONSOLE <machine> <seconds>: presses Enter and shows what comes.
            "CONSOLE" => {
                let (name, seconds) = rest.split_once(' ').unwrap();
                let end = Instant::now() + Duration::from_secs(seconds.parse().unwrap());
                let mut stream = match cml.console(name, Duration::from_secs(1)) {
                    Ok(stream) => stream,
                    Err(error) => {
                        println!("error: {error}");
                        continue;
                    }
                };
                println!("write: {:?}", stream.write_all(b"\r"));
                let mut part = [0; 4096];
                while Instant::now() < end {
                    match stream.read(&mut part) {
                        Ok(0) => {
                            println!("closed");
                            break;
                        }
                        Ok(size) => println!("{:?}", String::from_utf8_lossy(&part[..size])),
                        Err(_) => {}
                    }
                }
            }
            _ => println!("?"),
        }
    }
}
