//! The encrypted device link (PHONE_NEXT_PLAN F2, decisions E1/E2/E7). No I/O, no files.
//!
//! Every phone ↔ PC frame is a Noise transport message over the link's WebSocket:
//! `Noise_XX_25519_ChaChaPoly_BLAKE2s` for a first pairing with a PC the phone found by the
//! LAN scan (the phone learns this PC's key; both sides show a 6-digit [`pairing_code`]),
//! `Noise_IK_25519_ChaChaPoly_BLAKE2s` when the phone already holds this PC's key (from an
//! earlier pairing or the QR code). No plain-text fallback: an old phone build is refused.
//!
//! Frame format: each WebSocket text frame is base64 of one Noise message; its plaintext is
//! one chunk of a text frame: 1 flag byte (1 = more chunks follow, 0 = last) + UTF-8 bytes.
//! The TypeScript twin is `typescript/client/src/noise.ts`; `tests::VECTORS` pins both to the
//! same bytes.
//!
//! Where the PC's static key lives (a file in the config dir) is the app's business: it builds a
//! [`StaticKey`] with [`StaticKey::from_private`] / [`StaticKey::generate`].

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use snow::{Builder, TransportState};
pub use snow::HandshakeState;

pub const PROLOGUE: &[u8] = b"nervedeck-link-v1";
const PARAMS_XX: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
const PARAMS_IK: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
const MAX_MESSAGE: usize = 65535;
const TAG_LEN: usize = 16;
const CHUNK: usize = MAX_MESSAGE - TAG_LEN - 1;
/// Reassembled frames above this are refused (a broken or hostile peer).
const MAX_FRAME: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    Xx,
    Ik,
}

impl Pattern {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "XX" => Some(Self::Xx),
            "IK" => Some(Self::Ik),
            _ => None,
        }
    }

    pub fn params(self) -> &'static str {
        match self {
            Self::Xx => PARAMS_XX,
            Self::Ik => PARAMS_IK,
        }
    }
}

#[derive(Clone)]
pub struct StaticKey {
    pub private: Vec<u8>,
    pub public: Vec<u8>,
}

impl StaticKey {
    /// The public key as the phone stores and the QR code carries it.
    pub fn public_b64(&self) -> String {
        B64.encode(&self.public)
    }

    /// A fresh random key.
    pub fn generate() -> Self {
        let kp = Builder::new(PARAMS_XX.parse().expect("valid Noise params"))
            .generate_keypair()
            .expect("x25519 key generation");
        Self { private: kp.private, public: kp.public }
    }

    /// The key whose private half is `private` (32 bytes).
    pub fn from_private(private: Vec<u8>) -> Option<Self> {
        let public = public_of(&private)?;
        Some(Self { private, public })
    }

    /// Parse the hex a key file holds.
    pub fn from_hex(text: &str) -> Option<Self> {
        Self::from_private(hex_decode(text.trim())?)
    }

    pub fn private_hex(&self) -> String {
        hex_encode(&self.private)
    }
}

pub fn public_of(private: &[u8]) -> Option<Vec<u8>> {
    let key: [u8; 32] = private.try_into().ok()?;
    Some(x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(key)).as_bytes().to_vec())
}

pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}

/// A responder for the phone's first handshake message.
pub fn responder(pattern: Pattern, key: &StaticKey) -> Result<HandshakeState, snow::Error> {
    Builder::new(pattern.params().parse()?)
        .local_private_key(&key.private)?
        .prologue(PROLOGUE)?
        .build_responder()
}

/// Test and fixture use only: a responder with a fixed ephemeral key (deterministic bytes).
pub fn responder_with_ephemeral(pattern: Pattern, key: &StaticKey, ephemeral: &[u8]) -> Result<HandshakeState, snow::Error> {
    Builder::new(pattern.params().parse()?)
        .local_private_key(&key.private)?
        .prologue(PROLOGUE)?
        .fixed_ephemeral_key_for_testing_only(ephemeral)
        .build_responder()
}

/// A phone-side initiator in Rust: for the host's loopback tests, fixtures and tools (the
/// phone itself uses the TypeScript client). `ephemeral` = a fixed key for deterministic bytes.
pub fn initiator(
    pattern: Pattern,
    own: &StaticKey,
    remote_public: Option<&[u8]>,
    ephemeral: Option<&[u8]>,
) -> Result<HandshakeState, snow::Error> {
    let mut b = Builder::new(pattern.params().parse()?).local_private_key(&own.private)?.prologue(PROLOGUE)?;
    if let Some(e) = ephemeral {
        b = b.fixed_ephemeral_key_for_testing_only(e);
    }
    if let Some(r) = remote_public {
        b = b.remote_public_key(r)?;
    }
    b.build_initiator()
}

/// The 6-digit code both sides show while pairing over XX (E7).
pub fn pairing_code(handshake_hash: &[u8]) -> String {
    let n = u32::from_be_bytes([handshake_hash[0], handshake_hash[1], handshake_hash[2], handshake_hash[3]]);
    format!("{:06}", n % 1_000_000)
}

pub fn decode_b64(text: &str) -> Option<Vec<u8>> {
    B64.decode(text).ok()
}

pub fn encode_b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

#[derive(Debug)]
pub enum OpenError {
    NotBase64,
    Tampered,
    TooLarge,
    NotUtf8,
}

/// First plaintext byte of a chunk: bit 0 = more chunks follow, bit 1 = the frame is raw bytes
/// (a binary frame), not UTF-8 text. Only a link in binary mode (`hello.caps.binary`) uses bit 1.
const MORE: u8 = 1;
const RAW: u8 = 2;

/// One whole frame, once its last chunk is in.
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Text(String),
    Bytes(Vec<u8>),
}

/// The finished link: seals outgoing frames, opens incoming ones.
///
/// Two transports of the same Noise messages: **text** (each message base64 in a WebSocket text
/// frame; every phone from before binary mode) and **binary** (each message is one WebSocket
/// binary frame, no base64, 1.0x instead of 1.33x). Which one is not the link's business.
pub struct Link {
    transport: TransportState,
    inbox: Vec<u8>,
    inbox_raw: bool,
}

impl Link {
    pub fn new(transport: TransportState) -> Self {
        Self { transport, inbox: Vec::new(), inbox_raw: false }
    }

    /// The peer's static key (a phone's identity on the PC).
    pub fn remote_static(&self) -> Option<Vec<u8>> {
        self.transport.get_remote_static().map(<[u8]>::to_vec)
    }

    /// One frame → its Noise messages, in order.
    fn seal_messages(&mut self, data: &[u8], raw: bool) -> Result<Vec<Vec<u8>>, snow::Error> {
        let mut out = Vec::with_capacity(data.len() / CHUNK + 1);
        let mut buf = vec![0u8; MAX_MESSAGE];
        let mut at = 0;
        loop {
            let end = (at + CHUNK).min(data.len());
            let mut plain = Vec::with_capacity(end - at + 1);
            plain.push(if end < data.len() { MORE } else { 0 } | if raw { RAW } else { 0 });
            plain.extend_from_slice(&data[at..end]);
            let n = self.transport.write_message(&plain, &mut buf)?;
            out.push(buf[..n].to_vec());
            at = end;
            if at >= data.len() {
                return Ok(out);
            }
        }
    }

    /// One text frame → WebSocket text frames (base64 Noise messages), in order.
    pub fn seal(&mut self, text: &str) -> Result<Vec<String>, snow::Error> {
        Ok(self.seal_messages(text.as_bytes(), false)?.iter().map(|m| B64.encode(m)).collect())
    }

    /// One text frame → WebSocket binary frames (raw Noise messages), in order.
    pub fn seal_text_raw(&mut self, text: &str) -> Result<Vec<Vec<u8>>, snow::Error> {
        self.seal_messages(text.as_bytes(), false)
    }

    /// One binary frame → WebSocket binary frames (raw Noise messages), in order.
    pub fn seal_bytes(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, snow::Error> {
        self.seal_messages(bytes, true)
    }

    /// One Noise message → the whole frame once its last chunk is in.
    pub fn open_raw(&mut self, message: &[u8]) -> Result<Option<Frame>, OpenError> {
        let mut plain = vec![0u8; message.len()];
        let n = self.transport.read_message(message, &mut plain).map_err(|_| OpenError::Tampered)?;
        let Some((&flags, part)) = plain[..n].split_first() else {
            return Err(OpenError::Tampered);
        };
        if self.inbox.len() + part.len() > MAX_FRAME {
            self.inbox.clear();
            return Err(OpenError::TooLarge);
        }
        if self.inbox.is_empty() {
            self.inbox_raw = flags & RAW != 0;
        }
        self.inbox.extend_from_slice(part);
        if flags & MORE != 0 {
            return Ok(None);
        }
        let bytes = std::mem::take(&mut self.inbox);
        if self.inbox_raw {
            return Ok(Some(Frame::Bytes(bytes)));
        }
        String::from_utf8(bytes).map(|t| Some(Frame::Text(t))).map_err(|_| OpenError::NotUtf8)
    }

    /// One WebSocket text frame → the whole text frame once its last chunk is in.
    pub fn open(&mut self, frame: &str) -> Result<Option<String>, OpenError> {
        let message = B64.decode(frame).map_err(|_| OpenError::NotBase64)?;
        match self.open_raw(&message)? {
            None => Ok(None),
            Some(Frame::Text(t)) => Ok(Some(t)),
            // A binary frame on a text link: the peer is not following the negotiated mode.
            Some(Frame::Bytes(_)) => Err(OpenError::NotUtf8),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixed keys → fixed bytes; `typescript/client/test/noise.test.mjs` checks the TS
    /// initiator against the same values. Regenerate both with
    /// `cargo test -p nervedeck-link-noise print_vectors -- --ignored --nocapture`.
    struct Vector {
        pattern: Pattern,
        msgs: [&'static str; 3],
        hash: &'static str,
        to_phone: &'static str,
        to_pc: &'static str,
        /// Binary mode: a second PC→phone frame of raw bytes, a third of text, and a phone→PC raw one.
        raw: [&'static str; 3],
    }

    const PHONE_S: [u8; 32] = [1; 32];
    const PHONE_E: [u8; 32] = [2; 32];
    const PC_S: [u8; 32] = [3; 32];
    const PC_E: [u8; 32] = [4; 32];
    const TO_PHONE_TEXT: &str = r#"{"type":"approved"}"#;
    const TO_PC_TEXT: &str = r#"{"type":"hello","label":"NerveDeck on Android"}"#;

    /// (msgs, handshake hash, first PC→phone message, first phone→PC message), all hex.
    fn run(pattern: Pattern) -> (Vec<String>, String, String, String, [String; 3]) {
        let pc_public = public_of(&PC_S).unwrap();
        let mut phone = Builder::new(pattern.params().parse().unwrap())
            .local_private_key(&PHONE_S)
            .unwrap()
            .prologue(PROLOGUE)
            .unwrap()
            .fixed_ephemeral_key_for_testing_only(&PHONE_E);
        if pattern == Pattern::Ik {
            phone = phone.remote_public_key(&pc_public).unwrap();
        }
        let mut phone = phone.build_initiator().unwrap();
        let mut pc = Builder::new(pattern.params().parse().unwrap())
            .local_private_key(&PC_S)
            .unwrap()
            .prologue(PROLOGUE)
            .unwrap()
            .fixed_ephemeral_key_for_testing_only(&PC_E)
            .build_responder()
            .unwrap();
        let mut msgs = Vec::new();
        let mut buf = [0u8; 1024];
        let mut scratch = [0u8; 1024];
        let n = phone.write_message(&[], &mut buf).unwrap();
        pc.read_message(&buf[..n], &mut scratch).unwrap();
        msgs.push(hex_encode(&buf[..n]));
        let n = pc.write_message(&[], &mut buf).unwrap();
        phone.read_message(&buf[..n], &mut scratch).unwrap();
        msgs.push(hex_encode(&buf[..n]));
        if pattern == Pattern::Xx {
            let n = phone.write_message(&[], &mut buf).unwrap();
            pc.read_message(&buf[..n], &mut scratch).unwrap();
            msgs.push(hex_encode(&buf[..n]));
        } else {
            msgs.push(String::new());
        }
        let hash = hex_encode(pc.get_handshake_hash());
        assert_eq!(hash, hex_encode(phone.get_handshake_hash()));
        let mut pc = Link::new(pc.into_transport_mode().unwrap());
        let mut phone = Link::new(phone.into_transport_mode().unwrap());
        assert_eq!(pc.remote_static(), Some(public_of(&PHONE_S).unwrap()));
        let to_phone = pc.seal(TO_PHONE_TEXT).unwrap();
        assert_eq!(phone.open(&to_phone[0]).unwrap().as_deref(), Some(TO_PHONE_TEXT));
        let to_pc = phone.seal(TO_PC_TEXT).unwrap();
        assert_eq!(pc.open(&to_pc[0]).unwrap().as_deref(), Some(TO_PC_TEXT));
        let hex = |b64: &str| hex_encode(&B64.decode(b64).unwrap());
        let raw_bytes = pc.seal_bytes(&[1, 2, 3, 250]).unwrap();
        assert_eq!(phone.open_raw(&raw_bytes[0]).unwrap(), Some(Frame::Bytes(vec![1, 2, 3, 250])));
        let raw_text = pc.seal_text_raw("é binary").unwrap();
        assert_eq!(phone.open_raw(&raw_text[0]).unwrap(), Some(Frame::Text("é binary".into())));
        let raw_to_pc = phone.seal_bytes(&[9, 9]).unwrap();
        assert_eq!(pc.open_raw(&raw_to_pc[0]).unwrap(), Some(Frame::Bytes(vec![9, 9])));
        let raw = [hex_encode(&raw_bytes[0]), hex_encode(&raw_text[0]), hex_encode(&raw_to_pc[0])];
        (msgs, hash, hex(&to_phone[0]), hex(&to_pc[0]), raw)
    }

    const VECTORS: &[Vector] = &[
        Vector {
            pattern: Pattern::Xx,
            msgs: [
                "ce8d3ad1ccb633ec7b70c17814a5c76ecd029685050d344745ba05870e587d59",
                "ac01b2209e86354fb853237b5de0f4fab13c7fcbf433a61c019369617fecf10bd79d2e51b86962d5759770fd5394c7a3d176a38a7f9c9cb2967adadd5eace0b484d678c986fd1e7260787c9e602499fd36d5a3bc00d247f78cab29f9b9ab0c3e",
                "951423d8da4503430f19aa0ec8b533fddf9d0688be87c3486e53fd6916eb8627f77fef7e8b02e59dda180a3953ce3a16f45e9b192f3ba73ae7313b4b7137a35d",
            ],
            hash: "ae5772cecb68596ff77fd8f552aa2bd39248333a3ad129e780e68114d7bda7a1",
            to_phone: "22331e71b66a8ca070ffdefa74ac5ffc8233707ee91c7e8921ab5be401b217513e591812",
            to_pc: "8b87e7b69b4d011e4ea9eed1720bed29435bc0611f36804928c15b8dba056472bede2560ad276b627cfaed882c8e4137970b73cf6b6defd61d8e9a9df988ff0c",
            raw: ["fa1d0b73c66c28383726e35b5bcc20f19c7a075f37", "19eddca20b0a0c363c164fadc9abde1bb5769c66816a3ba43a90", "93fd7ac6a90b871f94d1df8ea19f0e7d7bd6d4"],
        },
        Vector {
            pattern: Pattern::Ik,
            msgs: [
                "ce8d3ad1ccb633ec7b70c17814a5c76ecd029685050d344745ba05870e587d594391bcfef3f1b0f051873c2103356110f8056ef928c4354783347c74dc7b71b78697fa42f8c04532d28e59ae0487a431ec15e4ec1c9abe8fd6b0a55da3c04c70",
                "ac01b2209e86354fb853237b5de0f4fab13c7fcbf433a61c019369617fecf10b96d468ed7dad22c0a5b909367490680b",
                "",
            ],
            hash: "f99a5f1bec76df6dd40918f1e42ec3bd50208f780b984564a8ffcff0963964c6",
            to_phone: "f057089721019edcbb247d12b425a259dba1a8f0d7b9ed981e2c7d9a2d78965cf9d2d774",
            to_pc: "485430a705eebe90b5182b59757fc3c378cf06acd7221317f3b0c8510b270b678d690211d0fb15f47c940b39250ff1bc60297a4c61d737486d628f4a4c28ed1c",
            raw: ["e4cce9b161da54119d592399baee700b665a8a2516", "d3a2528dec4481732c8f480b35782e608129736bed968beb2d05", "2bf7edb122e6135e4f0b4d482ab7e74bb6757a"],
        },
    ];

    #[test]
    #[ignore = "prints the vectors for both repos"]
    fn print_vectors() {
        for pattern in [Pattern::Xx, Pattern::Ik] {
            let (msgs, hash, to_phone, to_pc, raw) = run(pattern);
            println!("{pattern:?} msgs={msgs:?}\nhash={hash}\nto_phone={to_phone}\nto_pc={to_pc}\nraw={raw:?}\n");
        }
        println!("pc_public={}", hex_encode(&public_of(&PC_S).unwrap()));
    }

    #[test]
    fn vectors_match_the_phone() {
        for v in VECTORS {
            let (msgs, hash, to_phone, to_pc, raw) = run(v.pattern);
            assert_eq!(raw, v.raw.map(str::to_owned), "{:?}", v.pattern);
            assert_eq!(msgs, v.msgs.map(str::to_owned).to_vec(), "{:?}", v.pattern);
            assert_eq!(hash, v.hash);
            assert_eq!(to_phone, v.to_phone);
            assert_eq!(to_pc, v.to_pc);
        }
    }

    #[test]
    fn big_frames_are_chunked_and_reassembled() {
        let pc_key = StaticKey::from_private(PC_S.to_vec()).unwrap();
        let mut phone = Builder::new(PARAMS_XX.parse().unwrap()).local_private_key(&PHONE_S).unwrap().prologue(PROLOGUE).unwrap().build_initiator().unwrap();
        let mut pc = responder(Pattern::Xx, &pc_key).unwrap();
        let (mut buf, mut scratch) = ([0u8; 1024], [0u8; 1024]);
        let n = phone.write_message(&[], &mut buf).unwrap();
        pc.read_message(&buf[..n], &mut scratch).unwrap();
        let n = pc.write_message(&[], &mut buf).unwrap();
        phone.read_message(&buf[..n], &mut scratch).unwrap();
        let n = phone.write_message(&[], &mut buf).unwrap();
        pc.read_message(&buf[..n], &mut scratch).unwrap();
        assert_eq!(pairing_code(pc.get_handshake_hash()), pairing_code(phone.get_handshake_hash()));
        let mut pc = Link::new(pc.into_transport_mode().unwrap());
        let mut phone = Link::new(phone.into_transport_mode().unwrap());
        let big = "é".repeat(100_000); // 200 KB, multi-byte chars across chunk edges
        let frames = pc.seal(&big).unwrap();
        assert!(frames.len() >= 4);
        let mut got = None;
        for f in &frames {
            got = phone.open(f).unwrap();
        }
        assert_eq!(got.as_deref(), Some(big.as_str()));
        assert!(matches!(phone.open("bm90IG5vaXNl"), Err(OpenError::Tampered)));
    }

    fn pair() -> (Link, Link) {
        let pc_key = StaticKey::from_private(PC_S.to_vec()).unwrap();
        let mut phone = Builder::new(PARAMS_XX.parse().unwrap()).local_private_key(&PHONE_S).unwrap().prologue(PROLOGUE).unwrap().build_initiator().unwrap();
        let mut pc = responder(Pattern::Xx, &pc_key).unwrap();
        let (mut buf, mut scratch) = ([0u8; 1024], [0u8; 1024]);
        let n = phone.write_message(&[], &mut buf).unwrap();
        pc.read_message(&buf[..n], &mut scratch).unwrap();
        let n = pc.write_message(&[], &mut buf).unwrap();
        phone.read_message(&buf[..n], &mut scratch).unwrap();
        let n = phone.write_message(&[], &mut buf).unwrap();
        pc.read_message(&buf[..n], &mut scratch).unwrap();
        (Link::new(pc.into_transport_mode().unwrap()), Link::new(phone.into_transport_mode().unwrap()))
    }

    #[test]
    fn binary_mode_carries_text_and_bytes_without_base64() {
        let (mut pc, mut phone) = pair();
        let text = "é".repeat(100_000);
        let blob: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let mut got = Vec::new();
        for m in pc.seal_text_raw(&text).unwrap().iter().chain(pc.seal_bytes(&blob).unwrap().iter()) {
            if let Some(f) = phone.open_raw(m).unwrap() {
                got.push(f);
            }
        }
        assert_eq!(got, vec![Frame::Text(text.clone()), Frame::Bytes(blob.clone())]);
        // The same bytes cost 1.0x, not 1.33x, on the wire.
        let raw = pc.seal_bytes(&blob).unwrap();
        let b64 = pc.seal(&"x".repeat(blob.len())).unwrap();
        let (raw_len, b64_len): (usize, usize) = (raw.iter().map(Vec::len).sum(), b64.iter().map(String::len).sum());
        assert!(raw_len < blob.len() + 256 && b64_len > blob.len() * 4 / 3);
        for m in &raw {
            phone.open_raw(m).unwrap();
        }
        for m in &b64 {
            phone.open(m).unwrap();
        }
        // A text link refuses a binary frame; the text path still works.
        let f = pc.seal_bytes(b"x").unwrap();
        assert!(phone.open(&B64.encode(&f[0])).is_err());
        let f = pc.seal("hi").unwrap();
        assert_eq!(phone.open(&f[0]).unwrap().as_deref(), Some("hi"));
    }

    #[test]
    fn codes_are_six_digits() {
        assert_eq!(pairing_code(&[0, 0, 0, 7]), "000007");
        assert_eq!(pairing_code(&[0xff; 4]), "967295");
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(hex_decode(&hex_encode(&[0, 1, 254, 255])), Some(vec![0, 1, 254, 255]));
        assert_eq!(hex_decode("abc"), None);
    }
}
