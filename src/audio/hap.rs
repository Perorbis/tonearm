//! HomeKit pairing, as AirPlay 2 speakers ask for it, and the encryption that follows.
//!
//! - **Transient pairing** (most speakers, a Mac open to everyone on the network): SRP-6a with
//!   the fixed code 3939, no keys kept. Its shared secret encrypts the session.
//! - **PIN pairing** (a Mac asking for a code, speakers set to require one): the speaker shows
//!   a code, SRP-6a with that code, then each side signs its long-term Ed25519 key over the
//!   SRP secret. Tonearm keeps the speaker's key ([`Identity`]); later sessions only need
//!   **pair-verify** (an X25519 exchange, signed with those keys).
//!
//! After either, the RTSP connection runs encrypted: ChaCha20-Poly1305 in frames of at most
//! 1024 bytes ([`Cipher`]).
//!
//! The steps follow HAP's pair-setup and pair-verify, as OwnTone and pyatv send them to
//! AirPlay 2 speakers.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hkdf::Hkdf;
use num_bigint::BigUint;
use sha2::{Digest, Sha512};

/// TLV8, the pairing messages' format: type, length, value, values over 255 bytes split
/// into runs of the same type.
pub mod tlv {
    pub const METHOD: u8 = 0;
    pub const IDENTIFIER: u8 = 1;
    pub const SALT: u8 = 2;
    pub const PUBLIC_KEY: u8 = 3;
    pub const PROOF: u8 = 4;
    pub const ENCRYPTED: u8 = 5;
    pub const STATE: u8 = 6;
    pub const ERROR: u8 = 7;
    pub const SIGNATURE: u8 = 10;
    pub const FLAGS: u8 = 19;

    pub fn encode(items: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for &(ty, value) in items {
            if value.is_empty() {
                out.extend_from_slice(&[ty, 0]);
            }
            for chunk in value.chunks(255) {
                out.push(ty);
                out.push(chunk.len() as u8);
                out.extend_from_slice(chunk);
            }
        }
        out
    }

    /// The items in order, a split value joined again.
    pub fn decode(mut data: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let mut out: Vec<(u8, Vec<u8>)> = Vec::new();
        let mut last_full = false;
        while data.len() >= 2 {
            let (ty, len) = (data[0], data[1] as usize);
            let Some(value) = data.get(2..2 + len) else { break };
            match out.last_mut() {
                // A run continues only after a full 255-byte piece.
                Some((t, v)) if *t == ty && last_full => v.extend_from_slice(value),
                _ => out.push((ty, value.to_vec())),
            }
            last_full = len == 255;
            data = &data[2 + len..];
        }
        out
    }

    pub fn get(items: &[(u8, Vec<u8>)], ty: u8) -> Option<&[u8]> {
        items.iter().find(|(t, _)| *t == ty).map(|(_, v)| v.as_slice())
    }
}

/// Why pairing stopped.
#[derive(Debug, Clone, PartialEq)]
pub enum PairError {
    /// The speaker wants a code shown on it (or its password) instead.
    NeedsPin,
    /// The code (or password) was wrong.
    WrongPin,
    /// The keys kept from pairing no longer work: the speaker forgot Tonearm.
    Forgotten,
    Other(String),
}

impl std::fmt::Display for PairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PairError::NeedsPin => write!(f, "the speaker asks for a code"),
            PairError::WrongPin => write!(f, "the code didn't match"),
            PairError::Forgotten => write!(f, "the speaker no longer knows Tonearm"),
            PairError::Other(s) => write!(f, "{s}"),
        }
    }
}

fn other(s: impl Into<String>) -> PairError {
    PairError::Other(s.into())
}

/// Sends one pairing message: (path, TLV body) → (RTSP status, TLV body).
pub type Post<'a> = dyn FnMut(&str, &[u8]) -> Result<(u16, Vec<u8>), String> + 'a;

fn post(send: &mut Post, path: &str, items: &[(u8, &[u8])]) -> Result<Vec<(u8, Vec<u8>)>, PairError> {
    let (status, body) = send(path, &tlv::encode(items)).map_err(PairError::Other)?;
    match status {
        200 => {}
        470 | 401 | 403 => return Err(PairError::NeedsPin),
        n => return Err(other(format!("the speaker refused pairing ({n})"))),
    }
    let reply = tlv::decode(&body);
    if let Some(e) = tlv::get(&reply, tlv::ERROR) {
        return Err(match e.first() {
            // kTLVError_Authentication: the code (or the keys) didn't match.
            Some(2) => PairError::WrongPin,
            Some(3) => other("the speaker wants a pause before the next try"),
            Some(5) => other("the speaker can't pair with more devices"),
            Some(6) => other("the speaker is pairing with another device"),
            Some(n) => other(format!("the speaker stopped pairing (error {n})")),
            None => other("the speaker stopped pairing"),
        });
    }
    Ok(reply)
}

// ---------------------------------------------------------------------------------------------
// Keys and ciphers

/// HKDF-SHA-512, 32 bytes out.
pub fn hkdf(ikm: &[u8], salt: &str, info: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    // 32 bytes is always a valid HKDF-SHA-512 length.
    let _ = Hkdf::<Sha512>::new(Some(salt.as_bytes()), ikm).expand(info.as_bytes(), &mut out);
    out
}

fn nonce(counter: u64) -> Nonce {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&counter.to_le_bytes());
    Nonce::from(n)
}

/// The nonce of a pairing message: four zero bytes, then its 8-byte name ("PS-Msg05").
fn named_nonce(name: &[u8; 8]) -> Nonce {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(name);
    Nonce::from(n)
}

fn aead(key: &[u8; 32]) -> ChaCha20Poly1305 {
    // A 32-byte key always fits.
    ChaCha20Poly1305::new_from_slice(key).expect("32-byte key")
}

fn seal(key: &[u8; 32], nonce: &Nonce, aad: &[u8], plain: &[u8]) -> Vec<u8> {
    aead(key).encrypt(nonce, Payload { msg: plain, aad }).unwrap_or_default()
}

fn open(key: &[u8; 32], nonce: &Nonce, aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    aead(key).decrypt(nonce, Payload { msg: sealed, aad }).ok()
}

/// An encrypted stream's two directions after pairing: frames of a little-endian length (at
/// most 1024), that many encrypted bytes and a 16-byte tag; the length is the associated data
/// and each direction counts its frames for the nonce.
pub struct Cipher {
    write: ChaCha20Poly1305,
    read: ChaCha20Poly1305,
    written: u64,
    read_count: u64,
}

const FRAME: usize = 1024;

impl Cipher {
    pub fn new(secret: &[u8], salt: &str, write_info: &str, read_info: &str) -> Cipher {
        Cipher { write: aead(&hkdf(secret, salt, write_info)), read: aead(&hkdf(secret, salt, read_info)), written: 0, read_count: 0 }
    }

    /// The RTSP connection, seen from the sender.
    pub fn control(secret: &[u8]) -> Cipher {
        Cipher::new(secret, "Control-Salt", "Control-Write-Encryption-Key", "Control-Read-Encryption-Key")
    }

    /// The event connection: the speaker opened it, so the keys swap sides.
    pub fn events(secret: &[u8]) -> Cipher {
        Cipher::new(secret, "Events-Salt", "Events-Read-Encryption-Key", "Events-Write-Encryption-Key")
    }

    pub fn seal(&mut self, plain: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(plain.len() + plain.len().div_ceil(FRAME) * 18);
        for chunk in plain.chunks(FRAME) {
            let len = (chunk.len() as u16).to_le_bytes();
            let sealed = self.write.encrypt(&nonce(self.written), Payload { msg: chunk, aad: &len }).unwrap_or_default();
            self.written += 1;
            out.extend_from_slice(&len);
            out.extend_from_slice(&sealed);
        }
        out
    }

    /// Decrypts the whole frames at the start of `buf` (removing them) into plain bytes; a
    /// partial frame stays for the next read.
    pub fn open(&mut self, buf: &mut Vec<u8>) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut at = 0;
        while buf.len() - at >= 2 {
            let len = u16::from_le_bytes([buf[at], buf[at + 1]]) as usize;
            let end = at + 2 + len + 16;
            if buf.len() < end {
                break;
            }
            let plain = self
                .read
                .decrypt(&nonce(self.read_count), Payload { msg: &buf[at + 2..end], aad: &buf[at..at + 2] })
                .map_err(|_| "AirPlay: the speaker's reply didn't decrypt".to_string())?;
            self.read_count += 1;
            out.extend_from_slice(&plain);
            at = end;
        }
        buf.drain(..at);
        Ok(out)
    }
}

/// AirPlay 2's audio key (`shk`, sent to the speaker in the stream's SETUP): each packet's
/// audio is ChaCha20-Poly1305 with the RTP timestamp and SSRC as associated data, followed by
/// the tag and the nonce's last 8 bytes (the sequence number, so a resent packet is the same).
pub struct AudioKey {
    key: [u8; 32],
    aead: ChaCha20Poly1305,
}

impl AudioKey {
    pub fn random() -> AudioKey {
        let key: [u8; 32] = random();
        AudioKey { key, aead: aead(&key) }
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.key
    }

    pub fn seal_packet(&self, header: &[u8; 12], payload: &[u8], seq: u16) -> Vec<u8> {
        let mut n = [0u8; 12];
        n[4..6].copy_from_slice(&seq.to_le_bytes());
        let sealed = self.aead.encrypt(&Nonce::from(n), Payload { msg: payload, aad: &header[4..12] }).unwrap_or_default();
        let mut out = Vec::with_capacity(12 + sealed.len() + 8);
        out.extend_from_slice(header);
        out.extend_from_slice(&sealed);
        out.extend_from_slice(&n[4..]);
        out
    }
}

// ---------------------------------------------------------------------------------------------
// SRP-6a, 3072-bit group (RFC 5054), SHA-512, as HomeKit uses it

const N_HEX: &str = concat!(
    "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B",
    "139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485",
    "B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1F",
    "E649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23",
    "DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32",
    "905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF69558",
    "17183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521",
    "ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D7",
    "1E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B1817",
    "7B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82",
    "D120A93AD2CAFFFFFFFFFFFFFFFF",
);
const N_LEN: usize = 384;
const USER: &str = "Pair-Setup";

fn sha512(parts: &[&[u8]]) -> [u8; 64] {
    let mut h = Sha512::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn pad(n: &BigUint) -> Vec<u8> {
    let b = n.to_bytes_be();
    let mut out = vec![0u8; N_LEN.saturating_sub(b.len())];
    out.extend_from_slice(&b);
    out
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    let _ = getrandom::fill(&mut b);
    b
}

/// The client's side of one SRP exchange.
struct Srp {
    /// Our public value A.
    a_pub: Vec<u8>,
    /// Our proof M1.
    m1: [u8; 64],
    /// The speaker's proof M2 we expect.
    m2: [u8; 64],
    /// The session key K = H(S).
    key: [u8; 64],
}

impl Srp {
    fn new(code: &str, salt: &[u8], b_pub: &[u8]) -> Result<Srp, PairError> {
        Srp::with_secret(code, salt, b_pub, &random::<32>())
    }

    fn with_secret(code: &str, salt: &[u8], b_pub: &[u8], a_secret: &[u8]) -> Result<Srp, PairError> {
        let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).ok_or_else(|| other("SRP group"))?;
        let g = BigUint::from(5u32);
        let b = BigUint::from_bytes_be(b_pub);
        if (&b % &n) == BigUint::ZERO {
            return Err(other("the speaker sent a bad key"));
        }
        let a = BigUint::from_bytes_be(a_secret);
        let a_pub = g.modpow(&a, &n);
        let k = BigUint::from_bytes_be(&sha512(&[&n.to_bytes_be(), &pad(&g)]));
        let u = BigUint::from_bytes_be(&sha512(&[&pad(&a_pub), &pad(&b)]));
        if u == BigUint::ZERO {
            return Err(other("the speaker sent a bad key"));
        }
        let inner = sha512(&[USER.as_bytes(), b":", code.as_bytes()]);
        let x = BigUint::from_bytes_be(&sha512(&[salt, &inner]));
        let v = g.modpow(&x, &n);
        // S = (B - k·v)^(a + u·x) mod N, kept positive.
        let kv = (&k * &v) % &n;
        let base = ((&b % &n) + &n - kv) % &n;
        let s = base.modpow(&(&a + &u * &x), &n);
        let key = sha512(&[&s.to_bytes_be()]);
        let (hn, hg) = (sha512(&[&n.to_bytes_be()]), sha512(&[&g.to_bytes_be()]));
        let mut xor = [0u8; 64];
        for i in 0..64 {
            xor[i] = hn[i] ^ hg[i];
        }
        let a_bytes = a_pub.to_bytes_be();
        let m1 = sha512(&[&xor, &sha512(&[USER.as_bytes()]), salt, &a_bytes, b_pub, &key]);
        let m2 = sha512(&[&a_bytes, &m1, &key]);
        Ok(Srp { a_pub: a_bytes, m1, m2, key })
    }
}

/// M1 to M4: SRP with `code`; returns the session key once the speaker proved it knows it.
fn srp_exchange(send: &mut Post, code: &str, transient: bool) -> Result<Srp, PairError> {
    let mut m1: Vec<(u8, &[u8])> = vec![(tlv::STATE, &[1]), (tlv::METHOD, &[0])];
    if transient {
        m1.push((tlv::FLAGS, &[0x10]));
    }
    let m2 = post(send, "/pair-setup", &m1)?;
    let salt = tlv::get(&m2, tlv::SALT).ok_or_else(|| other("the speaker sent no salt"))?;
    let b_pub = tlv::get(&m2, tlv::PUBLIC_KEY).ok_or_else(|| other("the speaker sent no key"))?;
    let srp = Srp::new(code, salt, b_pub)?;
    let m4 = post(send, "/pair-setup", &[(tlv::STATE, &[3]), (tlv::PUBLIC_KEY, &srp.a_pub), (tlv::PROOF, &srp.m1)]).map_err(|e| match e {
        // Some receivers hang up on a wrong code instead of saying so.
        PairError::Other(_) if !transient => PairError::WrongPin,
        e => e,
    })?;
    let proof = tlv::get(&m4, tlv::PROOF).ok_or_else(|| other("the speaker sent no proof"))?;
    if proof != srp.m2 {
        return Err(PairError::WrongPin);
    }
    Ok(srp)
}

/// Transient pairing: the 64-byte shared secret for this session.
pub fn pair_transient(send: &mut Post) -> Result<Vec<u8>, PairError> {
    Ok(srp_exchange(send, "3939", true)?.key.to_vec())
}

/// PIN pairing with the code the speaker shows (after `/pair-pin-start`) or its password:
/// returns the speaker's id and long-term public key, to keep.
pub fn pair_pin(send: &mut Post, code: &str, me: &Identity) -> Result<(String, [u8; 32]), PairError> {
    let srp = srp_exchange(send, code, false)?;
    let signing = me.signing_key();
    let ltpk = signing.verifying_key().to_bytes();
    let x = hkdf(&srp.key, "Pair-Setup-Controller-Sign-Salt", "Pair-Setup-Controller-Sign-Info");
    let id = me.pairing_id.as_bytes();
    let signature = signing.sign(&[&x[..], id, &ltpk].concat()).to_bytes();
    let sub = tlv::encode(&[(tlv::IDENTIFIER, id), (tlv::PUBLIC_KEY, &ltpk), (tlv::SIGNATURE, &signature)]);
    let key = hkdf(&srp.key, "Pair-Setup-Encrypt-Salt", "Pair-Setup-Encrypt-Info");
    let sealed = seal(&key, &named_nonce(b"PS-Msg05"), &[], &sub);
    let m6 = post(send, "/pair-setup", &[(tlv::STATE, &[5]), (tlv::ENCRYPTED, &sealed)])?;
    let sealed = tlv::get(&m6, tlv::ENCRYPTED).ok_or_else(|| other("the speaker sent no keys"))?;
    let plain = open(&key, &named_nonce(b"PS-Msg06"), &[], sealed).ok_or_else(|| other("the speaker's keys didn't decrypt"))?;
    let items = tlv::decode(&plain);
    let speaker_id = tlv::get(&items, tlv::IDENTIFIER).ok_or_else(|| other("the speaker sent no id"))?;
    let speaker_ltpk: [u8; 32] = tlv::get(&items, tlv::PUBLIC_KEY).and_then(|k| k.try_into().ok()).ok_or_else(|| other("the speaker sent no key"))?;
    let signature = tlv::get(&items, tlv::SIGNATURE).and_then(|s| <[u8; 64]>::try_from(s).ok()).ok_or_else(|| other("the speaker sent no signature"))?;
    let x = hkdf(&srp.key, "Pair-Setup-Accessory-Sign-Salt", "Pair-Setup-Accessory-Sign-Info");
    let vk = VerifyingKey::from_bytes(&speaker_ltpk).map_err(|_| other("the speaker sent a bad key"))?;
    vk.verify_strict(&[&x[..], speaker_id, &speaker_ltpk].concat(), &Signature::from_bytes(&signature)).map_err(|_| other("the speaker's signature didn't match"))?;
    Ok((String::from_utf8_lossy(speaker_id).into_owned(), speaker_ltpk))
}

/// Pair-verify with the keys kept from PIN pairing: the 32-byte shared secret for this session.
pub fn pair_verify(send: &mut Post, me: &Identity, speaker_ltpk: &[u8; 32]) -> Result<Vec<u8>, PairError> {
    let secret: [u8; 32] = random();
    let public = x25519_dalek::x25519(secret, x25519_dalek::X25519_BASEPOINT_BYTES);
    let m2 = post(send, "/pair-verify", &[(tlv::STATE, &[1]), (tlv::PUBLIC_KEY, &public)]).map_err(|e| if e == PairError::NeedsPin { PairError::Forgotten } else { e })?;
    let theirs: [u8; 32] = tlv::get(&m2, tlv::PUBLIC_KEY).and_then(|k| k.try_into().ok()).ok_or_else(|| other("the speaker sent no key"))?;
    let shared = x25519_dalek::x25519(secret, theirs);
    let key = hkdf(&shared, "Pair-Verify-Encrypt-Salt", "Pair-Verify-Encrypt-Info");
    let sealed = tlv::get(&m2, tlv::ENCRYPTED).ok_or_else(|| other("the speaker sent no proof"))?;
    let plain = open(&key, &named_nonce(b"PV-Msg02"), &[], sealed).ok_or(PairError::Forgotten)?;
    let items = tlv::decode(&plain);
    let speaker_id = tlv::get(&items, tlv::IDENTIFIER).ok_or_else(|| other("the speaker sent no id"))?;
    let signature = tlv::get(&items, tlv::SIGNATURE).and_then(|s| <[u8; 64]>::try_from(s).ok()).ok_or_else(|| other("the speaker sent no signature"))?;
    let vk = VerifyingKey::from_bytes(speaker_ltpk).map_err(|_| PairError::Forgotten)?;
    vk.verify_strict(&[&theirs[..], speaker_id, &public].concat(), &Signature::from_bytes(&signature)).map_err(|_| PairError::Forgotten)?;
    let id = me.pairing_id.as_bytes();
    let signature = me.signing_key().sign(&[&public[..], id, &theirs].concat()).to_bytes();
    let sub = tlv::encode(&[(tlv::IDENTIFIER, id), (tlv::SIGNATURE, &signature)]);
    let sealed = seal(&key, &named_nonce(b"PV-Msg03"), &[], &sub);
    post(send, "/pair-verify", &[(tlv::STATE, &[3]), (tlv::ENCRYPTED, &sealed)]).map_err(|e| if e == PairError::WrongPin || e == PairError::NeedsPin { PairError::Forgotten } else { e })?;
    Ok(shared.to_vec())
}

// ---------------------------------------------------------------------------------------------
// Who Tonearm is to AirPlay 2 speakers, and the speakers it paired with

/// Kept in `airplay.json` in the settings folder.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Identity {
    /// The id pairing uses (a UUID).
    pub pairing_id: String,
    /// The device id sessions announce ("AA:BB:CC:DD:EE:FF").
    pub device_id: String,
    /// The Ed25519 key's seed, hex.
    seed: String,
    /// Speakers paired with a code: their device id → long-term public key, hex.
    #[serde(default)]
    speakers: BTreeMap<String, String>,
}

static IDENTITY: Mutex<Option<Identity>> = Mutex::new(None);

fn identity_file() -> PathBuf {
    crate::config::Dirs::new().config.join("airplay.json")
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len()).step_by(2).map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect()
}

impl Identity {
    fn generate() -> Identity {
        let r: [u8; 16] = random();
        let pairing_id = format!(
            "{}-{}-4{}-{}-{}",
            hex(&r[0..4]),
            hex(&r[4..6]),
            &hex(&r[6..8])[1..],
            hex(&[(r[8] & 0x3f) | 0x80, r[9]]),
            hex(&r[10..16])
        )
        .to_uppercase();
        let mut mac: [u8; 6] = random();
        // A locally administered, unicast address.
        mac[0] = (mac[0] & 0xfe) | 0x02;
        let device_id = mac.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
        Identity { pairing_id, device_id, seed: hex(&random::<32>()), speakers: BTreeMap::new() }
    }

    /// Tonearm's identity, made on first use.
    pub fn load() -> Identity {
        let mut slot = IDENTITY.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(id) = &*slot {
            return id.clone();
        }
        let path = identity_file();
        let id = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Identity>(&b).ok()).filter(|i| unhex(&i.seed).is_some_and(|s| s.len() == 32)).unwrap_or_else(|| {
            let id = Identity::generate();
            save(&path, &id);
            id
        });
        *slot = Some(id.clone());
        id
    }

    fn signing_key(&self) -> SigningKey {
        let seed: [u8; 32] = unhex(&self.seed).and_then(|s| s.try_into().ok()).unwrap_or([0; 32]);
        SigningKey::from_bytes(&seed)
    }

    /// The key a speaker gave when paired with a code.
    pub fn speaker_key(&self, speaker: &str) -> Option<[u8; 32]> {
        self.speakers.get(speaker).and_then(|k| unhex(k)).and_then(|k| k.try_into().ok())
    }

    /// Keeps (or with `None`, forgets) a speaker's key.
    pub fn set_speaker_key(speaker: &str, key: Option<[u8; 32]>) {
        let mut id = Identity::load();
        match key {
            Some(k) => id.speakers.insert(speaker.to_string(), hex(&k)),
            None => id.speakers.remove(speaker),
        };
        save(&identity_file(), &id);
        *IDENTITY.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
    }
}

fn save(path: &std::path::Path, id: &Identity) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(json) = serde_json::to_vec_pretty(id) else { return };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tlv_splits_and_joins_long_values() {
        let long = vec![7u8; 384];
        let enc = tlv::encode(&[(tlv::STATE, &[3]), (tlv::PUBLIC_KEY, &long), (tlv::PROOF, &[1, 2])]);
        // 3 + (2 + 255) + (2 + 129) + 4
        assert_eq!(enc.len(), 3 + 257 + 131 + 4);
        let dec = tlv::decode(&enc);
        assert_eq!(dec.len(), 3);
        assert_eq!(tlv::get(&dec, tlv::PUBLIC_KEY), Some(&long[..]));
        assert_eq!(tlv::get(&dec, tlv::PROOF), Some(&[1u8, 2][..]));
    }

    #[test]
    fn framed_cipher_round_trips_in_pieces() {
        let secret = [9u8; 64];
        let mut client = Cipher::control(&secret);
        // The speaker's side: its write key is our read key.
        let mut speaker = Cipher::new(&secret, "Control-Salt", "Control-Read-Encryption-Key", "Control-Write-Encryption-Key");
        let msg: Vec<u8> = (0..3000u32).map(|i| i as u8).collect();
        let mut wire = client.seal(&msg);
        assert_eq!(wire.len(), msg.len() + 3 * 18);
        // Arrives in two parts: the first holds one whole frame and a piece of the next.
        let mut rest = wire.split_off(1500);
        let first = speaker.open(&mut wire).unwrap();
        assert_eq!(first, &msg[..1024]);
        wire.append(&mut rest);
        let second = speaker.open(&mut wire).unwrap();
        assert_eq!([first, second].concat(), msg);
        assert!(wire.is_empty());
        // And back.
        let mut back = speaker.seal(b"RTSP/1.0 200 OK\r\n\r\n");
        assert_eq!(client.open(&mut back).unwrap(), b"RTSP/1.0 200 OK\r\n\r\n");
    }

    /// The speaker's side of SRP, written from RFC 5054 independently of the client's code:
    /// both must reach the same key and accept each other's proofs.
    #[test]
    fn srp_agrees_with_a_verifier() {
        let n = BigUint::parse_bytes(N_HEX.as_bytes(), 16).unwrap();
        assert_eq!(n.bits(), 3072);
        let g = BigUint::from(5u32);
        let salt = [0x11u8; 16];
        let code = "3939";
        let x = BigUint::from_bytes_be(&sha512(&[&salt, &sha512(&[b"Pair-Setup:3939"])]));
        let v = g.modpow(&x, &n);
        let b = BigUint::from_bytes_be(&[0x42u8; 32]);
        let k = BigUint::from_bytes_be(&sha512(&[&n.to_bytes_be(), &pad(&g)]));
        let b_pub = (&k * &v + g.modpow(&b, &n)) % &n;
        let client = Srp::with_secret(code, &salt, &b_pub.to_bytes_be(), &[0x24u8; 32]).unwrap();
        let a_pub = BigUint::from_bytes_be(&client.a_pub);
        let u = BigUint::from_bytes_be(&sha512(&[&pad(&a_pub), &pad(&b_pub)]));
        let s = (&a_pub * v.modpow(&u, &n)).modpow(&b, &n);
        let key = sha512(&[&s.to_bytes_be()]);
        assert_eq!(key, client.key);
        // The verifier's own M1, and the M2 it would send.
        let (hn, hg) = (sha512(&[&n.to_bytes_be()]), sha512(&[&g.to_bytes_be()]));
        let xor: Vec<u8> = hn.iter().zip(hg.iter()).map(|(a, b)| a ^ b).collect();
        let m1 = sha512(&[&xor, &sha512(&[b"Pair-Setup"]), &salt, &a_pub.to_bytes_be(), &b_pub.to_bytes_be(), &key]);
        assert_eq!(m1, client.m1);
        assert_eq!(sha512(&[&a_pub.to_bytes_be(), &m1, &key]), client.m2);
        // A wrong code gives a different key.
        assert_ne!(Srp::with_secret("1234", &salt, &b_pub.to_bytes_be(), &[0x24u8; 32]).unwrap().key, key);
    }

    #[test]
    fn identity_looks_like_apple_ids() {
        let id = Identity::generate();
        assert_eq!(id.pairing_id.len(), 36);
        assert_eq!(id.pairing_id.as_bytes()[14], b'4');
        assert_eq!(id.device_id.len(), 17);
        assert_eq!(unhex(&id.seed).unwrap().len(), 32);
        assert!(id.speaker_key("x").is_none());
    }
}
