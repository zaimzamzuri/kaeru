//! How two computers begin to talk. For the first time one of them shows a code and the other one types it; from then on they
//! know each other's key, and nobody else gets an answer. The handshakes are those of the Noise protocol.

use crate::key::{Identity, Key, mixed};
use crate::line::{Receiver, Sender, line};
use crate::{Trouble, is_near, tidy};
use snow::params::NoiseParams;
use snow::{Builder, HandshakeState};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// For two that know each other: the caller's key is only seen by the one it is meant for.
pub(crate) const TALK: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
/// For the first time. The code is mixed into the last message, so only who has it can read or write that one.
pub(crate) const PAIR: &str = "Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s";

/// "kae", and the version of all this.
const HELLO: [u8; 4] = *b"kae1";
const TO_TALK: u8 = b't';
const TO_PAIR: u8 = b'p';
const GO_ON: u8 = b'+';
/// What is in the messages of a greeting is short.
const MOST: usize = 1_024;
/// A greeting is quick. Whoever takes longer is somebody else.
const PATIENCE: Duration = Duration::from_secs(8);

/// Knows who may talk to this computer.
pub trait Keeper: Send + Sync {
    fn knows(&self, key: &Key) -> bool;
    /// The code that is shown right now. An error: there is none, or it was wrong too often.
    fn code(&self) -> Result<String, Trouble>;
    fn wrong(&self);
    /// Somebody typed the right code. Returns the name of this computer, or nothing if the code was used up meanwhile.
    fn paired(&self, code: &str, key: Key, name: &str, from: SocketAddr) -> Option<String>;
}

/// The letter that a no is told with.
fn letter(no: &Trouble) -> u8 {
    match no {
        Trouble::OtherVersion => b'v',
        Trouble::Other => b'o',
        Trouble::Stranger => b's',
        Trouble::NoCode => b'n',
        Trouble::WrongCode => b'w',
        Trouble::TooOften => b'x',
        _ => b'?',
    }
}

fn meaning(letter: u8) -> Trouble {
    match letter {
        b'v' => Trouble::OtherVersion,
        b'o' => Trouble::Other,
        b's' => Trouble::Stranger,
        b'n' => Trouble::NoCode,
        b'w' => Trouble::WrongCode,
        b'x' => Trouble::TooOften,
        _ => Trouble::NotOurs,
    }
}

pub(crate) fn pattern(name: &str) -> NoiseParams {
    name.parse().expect("the pattern is written correctly")
}

fn cut(e: io::Error) -> Trouble {
    match e.kind() {
        // It takes the call and says nothing: a program that means something else by this port.
        io::ErrorKind::UnexpectedEof => Trouble::NotOurs,
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Trouble::Nobody("it takes too long".into()),
        _ => Trouble::Broken(e.to_string()),
    }
}
fn unreadable(e: snow::Error) -> Trouble {
    Trouble::Broken(e.to_string())
}

fn send(tcp: &mut TcpStream, first: &[u8], message: &[u8]) -> Result<(), Trouble> {
    let mut out = first.to_vec();
    out.extend((message.len() as u16).to_be_bytes());
    out.extend(message);
    tcp.write_all(&out).map_err(cut)
}

fn take(tcp: &mut TcpStream) -> Result<Vec<u8>, Trouble> {
    let mut size = [0; 2];
    tcp.read_exact(&mut size).map_err(cut)?;
    let size = usize::from(u16::from_be_bytes(size));
    if size > MOST {
        return Err(Trouble::NotOurs);
    }
    let mut out = vec![0; size];
    tcp.read_exact(&mut out).map_err(cut)?;
    Ok(out)
}

/// The answer of the other side: its next message, or why there is none.
fn answer(tcp: &mut TcpStream) -> Result<Vec<u8>, Trouble> {
    let mut first = [0; 1];
    tcp.read_exact(&mut first).map_err(cut)?;
    if first[0] == GO_ON { take(tcp) } else { Err(meaning(first[0])) }
}

fn write(noise: &mut HandshakeState, inside: &[u8]) -> Result<Vec<u8>, Trouble> {
    let mut out = vec![0; MOST];
    let size = noise.write_message(inside, &mut out).map_err(unreadable)?;
    out.truncate(size);
    Ok(out)
}
fn read(noise: &mut HandshakeState, message: &[u8]) -> Result<Vec<u8>, snow::Error> {
    let mut out = vec![0; MOST];
    let size = noise.read_message(message, &mut out)?;
    out.truncate(size);
    Ok(out)
}
fn key_of(noise: &HandshakeState) -> Result<Key, Trouble> {
    let key = noise.get_remote_static().and_then(|k| <[u8; 32]>::try_from(k).ok());
    key.map(Key).ok_or_else(|| Trouble::Broken("no key came".into()))
}

/// "192.168.1.20", "bedroom-pc" or either of them with a port.
pub fn places(at: &str) -> Result<Vec<SocketAddr>, Trouble> {
    let at = at.trim();
    if at.is_empty() {
        return Err(Trouble::Nobody("no address".into()));
    }
    let at = if at.contains(':') { at.to_string() } else { format!("{at}:{}", crate::PORT) };
    let nobody = |e: io::Error| Trouble::Nobody(e.to_string());
    let all: Vec<SocketAddr> = at.to_socket_addrs().map_err(nobody)?.filter(SocketAddr::is_ipv4).collect();
    match all.iter().find(|a| !is_near(a.ip())) {
        Some(far) => Err(Trouble::Nobody(format!("{} is on the internet and not in your network", far.ip()))),
        None if all.is_empty() => Err(Trouble::Nobody("the name is not known".into())),
        None => Ok(all),
    }
}

fn connect(at: &SocketAddr) -> Result<TcpStream, Trouble> {
    let tcp = TcpStream::connect_timeout(at, Duration::from_secs(4)).map_err(|e| Trouble::Nobody(e.to_string()))?;
    ready(&tcp).map_err(cut)?;
    Ok(tcp)
}

fn ready(tcp: &TcpStream) -> io::Result<()> {
    // Each word of an answer goes out at once.
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(PATIENCE))?;
    tcp.set_write_timeout(Some(PATIENCE))
}

/// Calls a computer that this one knows.
pub fn call(at: &SocketAddr, me: &Identity, other: &Key) -> Result<(Sender, Receiver), Trouble> {
    let mut tcp = connect(at)?;
    let hello = [&HELLO[..], &[TO_TALK]].concat();
    let noise = Builder::new(pattern(TALK)).local_private_key(&me.secret).and_then(|b| b.remote_public_key(&other.0));
    let mut noise = noise.and_then(|b| b.prologue(&hello)).and_then(Builder::build_initiator).map_err(unreadable)?;
    let message = write(&mut noise, &[])?;
    send(&mut tcp, &hello, &message)?;
    let message = answer(&mut tcp)?;
    read(&mut noise, &message).map_err(unreadable)?;
    line(tcp, noise.into_stateless_transport_mode().map_err(unreadable)?).map_err(cut)
}

/// Gets to know a computer that shows a code. Returns its key and what it is called.
pub fn pair(at: &SocketAddr, me: &Identity, code: &str, name: &str) -> Result<(Key, String), Trouble> {
    let mut tcp = connect(at)?;
    let hello = [&HELLO[..], &[TO_PAIR]].concat();
    let code = mixed(code);
    let noise = Builder::new(pattern(PAIR)).local_private_key(&me.secret).and_then(|b| b.psk(3, &code));
    let mut noise = noise.and_then(|b| b.prologue(&hello)).and_then(Builder::build_initiator).map_err(unreadable)?;
    let message = write(&mut noise, &[])?;
    send(&mut tcp, &hello, &message)?;
    let message = answer(&mut tcp)?;
    read(&mut noise, &message).map_err(unreadable)?;
    let key = key_of(&noise)?;
    if key == me.key {
        return Err(Trouble::Ourselves);
    }
    let message = write(&mut noise, tidy(name).as_bytes())?;
    send(&mut tcp, &[], &message)?;
    // Only somebody with the code can have written this. Until it is here nothing is certain.
    let message = answer(&mut tcp)?;
    let noise = noise.into_stateless_transport_mode().map_err(unreadable)?;
    let mut inside = vec![0; MOST];
    let size = noise.read_message(0, &message, &mut inside).map_err(unreadable)?;
    Ok((key, tidy(&String::from_utf8_lossy(&inside[..size]))))
}

/// Greets whoever calls. A line comes back when it is somebody who may talk to us.
pub fn receive(
    mut tcp: TcpStream,
    me: &Identity,
    keeper: &dyn Keeper,
) -> Result<Option<(Sender, Receiver, Key)>, Trouble> {
    ready(&tcp).map_err(cut)?;
    match greet(&mut tcp, me, keeper) {
        Ok(None) => Ok(None),
        Ok(Some((noise, key))) => {
            let (sender, receiver) =
                line(tcp, noise.into_stateless_transport_mode().map_err(unreadable)?).map_err(cut)?;
            Ok(Some((sender, receiver, key)))
        }
        Err(no) => {
            let _ = tcp.write_all(&[letter(&no)]);
            let _ = tcp.shutdown(std::net::Shutdown::Write);
            Err(no)
        }
    }
}

fn greet(tcp: &mut TcpStream, me: &Identity, keeper: &dyn Keeper) -> Result<Option<(HandshakeState, Key)>, Trouble> {
    let from = tcp.peer_addr().map_err(cut)?;
    let mut hello = [0; 5];
    tcp.read_exact(&mut hello).map_err(cut)?;
    if hello[..3] != HELLO[..3] {
        return Err(Trouble::NotOurs);
    }
    if hello[3] != HELLO[3] {
        return Err(Trouble::OtherVersion);
    }
    let first = take(tcp)?;
    let builder =
        |name: &str| Builder::new(pattern(name)).local_private_key(&me.secret).and_then(|b| b.prologue(&hello));
    match hello[4] {
        TO_TALK => {
            let mut noise = builder(TALK).and_then(Builder::build_responder).map_err(unreadable)?;
            // It cannot be read: it was meant for another computer, one that had this address before.
            read(&mut noise, &first).map_err(|_| Trouble::Other)?;
            let key = key_of(&noise)?;
            if !keeper.knows(&key) {
                return Err(Trouble::Stranger);
            }
            let message = write(&mut noise, &[])?;
            send(tcp, &[GO_ON], &message)?;
            Ok(Some((noise, key)))
        }
        TO_PAIR => {
            let code = keeper.code()?;
            let secret = mixed(&code);
            let noise = builder(PAIR).and_then(|b| b.psk(3, &secret)).and_then(Builder::build_responder);
            let mut noise = noise.map_err(unreadable)?;
            read(&mut noise, &first).map_err(unreadable)?;
            let message = write(&mut noise, &[])?;
            send(tcp, &[GO_ON], &message)?;
            let last = take(tcp)?;
            let Ok(inside) = read(&mut noise, &last) else {
                keeper.wrong();
                return Err(Trouble::WrongCode);
            };
            let key = key_of(&noise)?;
            // A code lets in one. Somebody else may have been faster.
            let name = tidy(&String::from_utf8_lossy(&inside));
            let name = keeper.paired(&code, key, &name, from).ok_or(Trouble::NoCode)?;
            let noise = noise.into_stateless_transport_mode().map_err(unreadable)?;
            let mut out = vec![0; MOST];
            let size = noise.write_message(0, tidy(&name).as_bytes(), &mut out).map_err(unreadable)?;
            send(tcp, &[GO_ON], &out[..size])?;
            let _ = tcp.shutdown(std::net::Shutdown::Write);
            Ok(None)
        }
        _ => Err(Trouble::OtherVersion),
    }
}
