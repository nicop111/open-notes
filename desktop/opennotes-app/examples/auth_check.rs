//! Checks "confirm it's you": `auth_check [password]` checks the password (none: a wrong one)
//! and waits up to 10 s for a fingerprint.

fn main() {
    use opennotes_app::auth;
    let password = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "surely-wrong".into());
    println!("user {}", auth::user_name());
    println!("password accepted: {}", auth::check_password(&password));
    let (tx, rx) = std::sync::mpsc::channel();
    let check = auth::start_fingerprint(move |e| {
        let _ = tx.send(e);
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(event) => {
                println!("fingerprint: {event:?}");
                if matches!(
                    event,
                    auth::FingerEvent::Matched | auth::FingerEvent::Unavailable
                ) {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    drop(check);
    std::thread::sleep(std::time::Duration::from_millis(300));
}
