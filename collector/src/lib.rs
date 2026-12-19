mod api;
mod mcp;
mod store;

use std::env;
use std::error::Error;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use store::{Store, parse_reading, utc_now};

// Batch writes to spare the SD card; a power loss loses at most this much.
const FLUSH_EVERY: Duration = Duration::from_secs(60);

pub struct Config {
    pub udp_port: u16,
    pub db_path: String,
    pub api_port: u16,
}

impl Config {
    pub fn from_env() -> Result<Config, String> {
        Ok(Config {
            udp_port: port("TELEMETRY_UDP_PORT")?,
            db_path: setting("TELEMETRY_DB")?,
            api_port: port("TELEMETRY_API_PORT")?,
        })
    }
}

fn setting(name: &str) -> Result<String, String> {
    env::var(name).map_err(|_| format!("{name} is not set"))
}

fn port(name: &str) -> Result<u16, String> {
    setting(name)?.parse().map_err(|_| format!("{name} must be a port number"))
}

fn flush(store: &mut Store) {
    if let Err(e) = store.flush() {
        println!("Could not store {} readings, will retry: {e}", store.pending.len());
    }
}

pub fn run(config: Config) -> Result<(), Box<dyn Error>> {
    let Config { udp_port, db_path, api_port } = config;

    // systemd stops and restarts with SIGTERM: leave the loop, so the buffered
    // readings are written first.
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(signal, stop.clone()).map_err(|e| format!("Could not handle signals: {e}"))?;
    }

    let mut store = Store::open(&db_path).map_err(|e| format!("Could not open {db_path}: {e}"))?;
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, udp_port)).map_err(|e| format!("Could not bind the UDP port: {e}"))?;
    // Wake up regularly, so readings are flushed on time even if none arrive.
    sock.set_read_timeout(Some(Duration::from_secs(1))).map_err(|e| format!("Could not set a timeout: {e}"))?;

    println!("UDP Telemetry Server listening on {}:{udp_port}, storing in {db_path}", Ipv4Addr::UNSPECIFIED);

    api::start(Ipv4Addr::LOCALHOST, api_port, &db_path).map_err(|e| format!("Could not start the API: {e}"))?;
    println!("API listening on http://{}:{api_port}", Ipv4Addr::LOCALHOST);

    let mut buf = [0u8; 1024];
    let mut next_flush = Instant::now() + FLUSH_EVERY;
    while !stop.load(Ordering::Relaxed) {
        match sock.recv_from(&mut buf) {
            Ok((n, addr)) => {
                let sender = addr.ip().to_string();
                match parse_reading(&buf[..n], &sender) {
                    Ok((probe, mv, ma)) => store.add(probe, utc_now(), mv, ma),
                    Err(e) => println!("Ignored packet from {sender}: {e}"),
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => println!("UDP receive failed: {e}"),
        }
        if Instant::now() >= next_flush {
            flush(&mut store);
            next_flush = Instant::now() + FLUSH_EVERY;
        }
    }
    flush(&mut store);
    Ok(())
}
