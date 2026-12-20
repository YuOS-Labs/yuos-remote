//! Where this PC is, for the remote desktop: Windows' location service, as
//! allowed in Settings > Privacy & security > Location. Sent when a
//! connection starts, then every minute.

use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::time::Duration;

use ironrdp::client::rdp::RdpInputSender;
use windows::Devices::Geolocation::Geolocator;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

const INTERVAL: Duration = Duration::from_secs(60);
/// While the remote desktop is still opening its location channel.
const RETRY: Duration = Duration::from_secs(3);

/// Sends the location on the newest connection given to the returned sender.
pub fn start() -> Sender<RdpInputSender> {
    let (sender, connections) = std::sync::mpsc::channel::<RdpInputSender>();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let Ok(locator) = Geolocator::new() else { return };
        // Windows asks the user the first time.
        let _ = Geolocator::RequestAccessAsync().and_then(|request| request.join());
        let mut input = None;
        let mut wait = INTERVAL;
        loop {
            match connections.recv_timeout(wait) {
                Ok(connection) => input = Some(connection),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            wait = match (&input, position(&locator)) {
                (Some(input), Some((latitude, longitude, altitude))) => {
                    let delivered = input
                        .try_send_location(latitude, longitude, altitude, Duration::from_secs(5))
                        .is_ok_and(|delivery| matches!(delivery.wait(), Ok(Ok(()))));
                    if delivered { INTERVAL } else { RETRY }
                }
                _ => INTERVAL,
            };
        }
    });
    sender
}

fn position(locator: &Geolocator) -> Option<(f64, f64, i32)> {
    let point = locator.GetGeopositionAsync().ok()?.join().ok()?.Coordinate().ok()?.Point().ok()?.Position().ok()?;
    Some((point.Latitude, point.Longitude, point.Altitude.round() as i32))
}
