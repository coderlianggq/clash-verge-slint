//! The resident tray and the on-demand GUI communicate only via anonymous child
//! pipes. No public control socket is created for the UI. Closing either end
//! tears down the session, even when the peer exits unexpectedly.
use super::{Event, Msg, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{self, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::mpsc::{self, Sender},
    thread,
};
const MAX_FRAME: usize = 64 * 1024 * 1024;
fn write_frame(out: &mut impl Write, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    anyhow::ensure!(
        bytes.len() <= MAX_FRAME,
        tr!("消息过大", "Message too large")
    );
    out.write_all(&(bytes.len() as u32).to_le_bytes())?;
    out.write_all(&bytes)?;
    out.flush()?;
    Ok(())
}
fn read_frame<T: DeserializeOwned>(reader: &mut impl Read) -> Result<T> {
    let mut size = [0u8; 4];
    reader.read_exact(&mut size)?;
    let n = u32::from_le_bytes(size) as usize;
    anyhow::ensure!(
        n > 0 && n <= MAX_FRAME,
        tr!("消息长度无效", "Invalid message length")
    );
    let mut data = vec![0; n];
    reader.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}
pub fn launch(tx: Sender<Msg>, page: i32) -> Result<Sender<Event>> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--panel")
        .arg(page.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let (events, rx) = mpsc::channel::<Event>();
    thread::spawn(move || {
        for event in rx {
            if write_frame(&mut input, &event).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        while let Ok((op, a, b)) = read_frame::<(String, String, String)>(&mut output) {
            if tx.send(Msg::Action(op, a, b)).is_err() {
                break;
            }
        }
        let status = child.wait();
        let _ = tx.send(Msg::Action("page".into(), "-1".into(), String::new()));
        let _ = slint::invoke_from_event_loop(move || {
            super::panel_closed(status.is_ok_and(|s| s.success()))
        });
    });
    Ok(events)
}

pub fn connect() -> Sender<Msg> {
    let (tx, rx) = mpsc::channel::<Msg>();
    thread::spawn(move || {
        let mut out = io::stdout().lock();
        while let Ok(Msg::Action(op, a, b)) = rx.recv() {
            if write_frame(&mut out, &(op, a, b)).is_err() {
                break;
            }
        }
    });
    thread::spawn(|| {
        let mut input = io::stdin().lock();
        while let Ok(event) = read_frame::<Event>(&mut input) {
            if slint::invoke_from_event_loop(move || super::deliver(event)).is_err() {
                return;
            }
        }
        let _ = slint::quit_event_loop();
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_and_multiline_frames() {
        let mut data = vec![];
        write_frame(
            &mut data,
            &Event::Edit("编号".into(), "rules:\n- MATCH,DIRECT".into()),
        )
        .unwrap();
        write_frame(&mut data, &Event::Saved).unwrap();
        let mut r = data.as_slice();
        assert!(
            matches!(read_frame(&mut r).unwrap(),Event::Edit(a,b) if a=="编号"&&b.contains('\n'))
        );
        assert!(matches!(read_frame(&mut r).unwrap(), Event::Saved));
        assert!(read_frame::<Event>(&mut [255u8; 4].as_slice()).is_err());
    }
}
