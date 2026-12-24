//! Real serial ports.
//!
//! A thread of its own reads and writes. The buffer of the system holds only 4096 bytes on Windows, which
//! a fast board fills in 45 ms, and the app may be busy for longer than that. The sign of life still
//! comes from the app: when the app hangs, the machine has to stop.

use crate::{Port, PortInfo};
use serialport::{ClearBuffer, SerialPort, SerialPortType, UsbPortInfo};
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Boards and serial chips by the numbers they show on the USB. 0 stands for any product.
const KNOWN: &[(u16, u16, &str)] = &[
    (0x2341, 0x0043, "Arduino Uno"),
    (0x2341, 0x0001, "Arduino Uno"),
    (0x2341, 0x0243, "Arduino Uno"),
    (0x2A03, 0x0043, "Arduino Uno"),
    (0x2341, 0x0010, "Arduino Mega"),
    (0x2341, 0x0042, "Arduino Mega"),
    (0x2A03, 0x0042, "Arduino Mega"),
    (0x2341, 0x8036, "Arduino Leonardo"),
    (0x2341, 0x005E, "Arduino Nano RP2040"),
    (0x2341, 0, "Arduino"),
    (0x2A03, 0, "Arduino"),
    (0x16C0, 0x0483, "Teensy"),
    (0x2E8A, 0, "Raspberry Pi Pico"),
    (0x303A, 0, "ESP32"),
    (0x1A86, 0, "CH340, often a Nano or ESP32"),
    (0x10C4, 0xEA60, "CP210x, often an ESP32"),
    (0x0403, 0, "FTDI, often a Nano"),
];

fn known(u: &UsbPortInfo) -> Option<&'static str> {
    KNOWN.iter().find(|(v, p, _)| *v == u.vid && (*p == u.pid || *p == 0)).map(|k| k.2)
}

/// Label and rank, small numbers first.
fn describe(name: &str, kind: &SerialPortType) -> (String, u8) {
    match kind {
        SerialPortType::UsbPort(u) => {
            // Windows appends the port to the name of the product.
            let product = u.product.as_deref().unwrap_or("").replace(&format!("({name})"), "");
            match (known(u), product.trim()) {
                (Some(k), _) => (format!("{name}, {k}"), 0),
                (None, "") => (format!("{name}, USB"), 1),
                (None, p) => (format!("{name}, {p}"), 1),
            }
        }
        SerialPortType::BluetoothPort => (format!("{name}, Bluetooth"), 3),
        _ => (name.into(), 2),
    }
}

pub fn ports() -> Vec<PortInfo> {
    let found = serialport::available_ports().unwrap_or_default();
    let mut list: Vec<(u8, PortInfo)> = found
        .into_iter()
        // macOS lists every port twice, and the "tty" one waits for a modem.
        .filter(|p| !p.port_name.starts_with("/dev/tty."))
        .map(|p| {
            let (label, rank) = describe(&p.port_name, &p.port_type);
            (rank, PortInfo { name: p.port_name, label })
        })
        .collect();
    // COM10 comes after COM9.
    list.sort_by(|a, b| (a.0, a.1.name.len(), &a.1.name).cmp(&(b.0, b.1.name.len(), &b.1.name)));
    list.into_iter().map(|p| p.1).collect()
}

pub fn open(name: &str, baud: u32) -> Result<Box<dyn Port>, String> {
    let explain = |e: serialport::Error| {
        let there = serialport::available_ports().is_ok_and(|l| l.iter().any(|p| p.port_name == name));
        let denied = e.kind() == serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied);
        if !there {
            format!("There is no port {name}. Is the board plugged in? Some USB cables only charge and carry no data.")
        } else if denied && cfg!(target_os = "linux") {
            format!("You may not use {name}. Add yourself to the group \"dialout\" and log in again.")
        } else if denied || e.kind() == serialport::ErrorKind::NoDevice {
            format!("Another program uses {name}. Close the serial monitor of the Arduino IDE and other programs that talk to the board.")
        } else {
            format!("{name} could not be opened: {e}")
        }
    };
    if baud == 0 {
        return Err("The baud rate has to be larger than zero.".into());
    }
    // Boards with their own USB only send when somebody shows interest with this line.
    let builder = serialport::new(name, baud).timeout(Duration::from_millis(200)).dtr_on_open(true);
    let mut port = builder.open().map_err(explain)?;
    // On an ESP32 only both lines together leave the chip alone. One of them would hold it in reset.
    let _ = port.write_request_to_send(true);
    let _ = port.clear(ClearBuffer::All);
    Ok(Box::new(Threaded::new(name, port)))
}

/// What the thread needs from a port, so that a test can put something else in its place.
trait Wire: Read + Write + Send {
    fn waiting(&mut self) -> std::io::Result<usize>;
    /// The signal line that starts many boards again.
    fn signal(&mut self, on: bool) -> std::io::Result<()>;
}

impl Wire for Box<dyn SerialPort> {
    fn waiting(&mut self) -> std::io::Result<usize> {
        Ok(self.bytes_to_read()? as usize)
    }

    fn signal(&mut self, on: bool) -> std::io::Result<()> {
        Ok(self.write_data_terminal_ready(on)?)
    }
}

enum Order {
    Send(Vec<u8>),
    Restart,
}

#[derive(Default)]
struct Inbox {
    bytes: Vec<u8>,
    broken: Option<String>,
}

struct Threaded {
    /// Dropping it ends the thread.
    out: Option<Sender<Order>>,
    inbox: Arc<Mutex<Inbox>>,
    thread: Option<JoinHandle<()>>,
}

impl Threaded {
    fn new(name: &str, wire: impl Wire + 'static) -> Threaded {
        let (out, orders) = channel();
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let (shared, name) = (inbox.clone(), name.to_string());
        let thread = std::thread::spawn(move || {
            if let Err(e) = work(wire, &orders, &shared) {
                shared.lock().unwrap().broken =
                    Some(format!("The connection to {name} broke off. Is the cable still plugged in? ({e})"));
            }
        });
        Threaded { out: Some(out), inbox, thread: Some(thread) }
    }
}

fn work(mut wire: impl Wire, orders: &Receiver<Order>, inbox: &Mutex<Inbox>) -> std::io::Result<()> {
    let mut buffer = [0; 4096];
    loop {
        // Waiting here for something to send is also the pause between two looks at the input.
        match orders.recv_timeout(Duration::from_millis(2)) {
            Ok(Order::Send(bytes)) => wire.write_all(&bytes)?,
            Ok(Order::Restart) => {
                wire.signal(false)?;
                std::thread::sleep(Duration::from_millis(60));
                wire.signal(true)?;
            }
            Err(RecvTimeoutError::Timeout) => {}
            // Everything that was written before has been sent by now, also the last stop.
            Err(RecvTimeoutError::Disconnected) => return wire.flush(),
        }
        // Not for ever: a stop must get out even while data pours in.
        for _ in 0..16 {
            let n = wire.waiting()?;
            if n == 0 {
                break;
            }
            let n = wire.read(&mut buffer[..n.min(4096)])?;
            inbox.lock().unwrap().bytes.extend_from_slice(&buffer[..n]);
        }
    }
}

impl Port for Threaded {
    fn read(&mut self, into: &mut Vec<u8>) -> Result<(), String> {
        let mut inbox = self.inbox.lock().unwrap();
        into.append(&mut inbox.bytes);
        inbox.broken.clone().map_or(Ok(()), Err)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let sent = self.out.as_ref().is_some_and(|o| o.send(Order::Send(bytes.to_vec())).is_ok());
        if sent {
            return Ok(());
        }
        let broken = self.inbox.lock().unwrap().broken.clone();
        Err(broken.unwrap_or_else(|| "The connection to the board is closed.".into()))
    }

    fn restart(&mut self) {
        if let Some(o) = &self.out {
            let _ = o.send(Order::Restart);
        }
    }
}

impl Drop for Threaded {
    fn drop(&mut self) {
        self.out = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Sends everything back. Breaks when it gets an `x`.
    struct Echo {
        held: Vec<u8>,
        seen: Arc<Mutex<Vec<u8>>>,
        broken: bool,
    }

    impl Read for Echo {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            let n = into.len().min(self.held.len());
            into[..n].copy_from_slice(&self.held[..n]);
            self.held.drain(..n);
            Ok(n)
        }
    }

    impl Write for Echo {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.broken |= bytes.contains(&b'x');
            self.held.extend_from_slice(bytes);
            self.seen.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Wire for Echo {
        fn waiting(&mut self) -> std::io::Result<usize> {
            if self.broken { Err(std::io::Error::other("gone")) } else { Ok(self.held.len()) }
        }

        fn signal(&mut self, on: bool) -> std::io::Result<()> {
            self.seen.lock().unwrap().push(if on { b'^' } else { b'_' });
            Ok(())
        }
    }

    fn echo() -> (Threaded, Arc<Mutex<Vec<u8>>>) {
        let seen = Arc::new(Mutex::new(vec![]));
        (Threaded::new("COM1", Echo { held: vec![], seen: seen.clone(), broken: false }), seen)
    }

    fn until(mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed().as_secs() < 5, "nothing happened");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn bytes_go_through_in_order() {
        let (mut p, _) = echo();
        let want: Vec<u8> = (0..20_000).map(|i| b'a' + (i % 20) as u8).collect();
        for part in want.chunks(700) {
            p.write(part).unwrap();
        }
        let mut got = vec![];
        until(|| {
            p.read(&mut got).unwrap();
            got.len() == want.len()
        });
        assert_eq!(got, want);
    }

    #[test]
    fn the_last_words_still_go_out() {
        let (mut p, seen) = echo();
        p.write(b"12 ref 3\n").unwrap();
        p.write(b"!\n").unwrap();
        drop(p);
        assert!(seen.lock().unwrap().ends_with(b"!\n"));
    }

    #[test]
    fn a_restart_moves_the_signal_line_between_the_bytes() {
        let (mut p, seen) = echo();
        p.write(b"a").unwrap();
        p.restart();
        p.write(b"b").unwrap();
        until(|| seen.lock().unwrap().len() == 4);
        assert_eq!(*seen.lock().unwrap(), b"a_^b");
    }

    #[test]
    fn a_pulled_cable_is_an_error_with_a_sentence() {
        let (mut p, _) = echo();
        p.write(b"x").unwrap();
        let mut error = None;
        until(|| {
            error = p.read(&mut vec![]).err();
            error.is_some()
        });
        assert!(error.unwrap().contains("COM1 broke off"));
        until(|| p.write(b"!").is_err());
    }

    #[test]
    fn labels_name_the_board() {
        let usb = |vid, pid, product: &str| {
            let product = Some(product.to_string()).filter(|p| !p.is_empty());
            SerialPortType::UsbPort(UsbPortInfo { vid, pid, serial_number: None, manufacturer: None, product })
        };
        let label = |kind| describe("COM5", &kind).0;
        assert_eq!(label(usb(0x2341, 0x43, "Arduino Uno (COM5)")), "COM5, Arduino Uno");
        assert_eq!(label(usb(0x1234, 1, "USB Serial Device (COM5)")), "COM5, USB Serial Device");
        assert_eq!(label(usb(0x1234, 1, "")), "COM5, USB");
        assert_eq!(label(SerialPortType::BluetoothPort), "COM5, Bluetooth");
        assert_eq!(label(SerialPortType::Unknown), "COM5");
    }

    #[test]
    fn a_missing_port_is_explained() {
        let e = open("COM250", 115_200).err().unwrap();
        assert!(e.contains("There is no port COM250"), "{e}");
        // Whatever is plugged in, this must not fail.
        ports();
    }
}
