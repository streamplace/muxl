//! End-to-end MUXL GoP signing per algorithm: identically shaped S2PA leaf certs
//! (did:key CN, O=Streamplace), muxl's sign_segment_stream / verify_segments,
//! and per-segment byte overhead split into as-shipped vs c2pa reserve padding.

use std::io::Cursor;
use std::time::{Duration, Instant};

use der::Any;
use der::asn1::{BitString, Null};
use muxl_sign::{SignerKey, SigningAlg, cert, sign_segment_stream, verify_segments};
use rand::rngs::OsRng;
use serde_cbor::Value;
use spki::{AlgorithmIdentifierOwned, ObjectIdentifier, SubjectPublicKeyInfoOwned};

use crate::raw::{measure, us};

const ORG: &str = "Streamplace";
const MANIFEST: &str = r#"{"title":"Livestream Segment","assertions":[{"label":"c2pa.actions","data":{"actions":[{"action":"c2pa.created"},{"action":"c2pa.published"}]}},{"label":"cawg.metadata","data":{"@context":{"dc":"http://purl.org/dc/elements/1.1/"},"dc:creator":"did:plc:abcdefghijklmnopqrstuvwx","dc:title":"livestream","dc:date":"2026-12-06T00:00:00.000Z"}}]}"#;
const PLC: &str = "did:plc:abcdefghijklmnopqrstuvwx";

struct Identity {
    name: &'static str,
    alg: SigningAlg,
    cert_pem: String,
    key_pem: String,
    cert_der_len: usize,
}

fn did_key(codec: u64, key: &[u8]) -> String {
    let mut payload = Vec::with_capacity(key.len() + 3);
    let mut c = codec;
    loop {
        let b = (c & 0x7f) as u8;
        c >>= 7;
        if c == 0 {
            payload.push(b);
            break;
        }
        payload.push(b | 0x80);
    }
    payload.extend_from_slice(key);
    format!("did:key:z{}", bs58::encode(payload).into_string())
}

fn alg_id(oid: &str, null_params: bool) -> AlgorithmIdentifierOwned {
    AlgorithmIdentifierOwned {
        oid: ObjectIdentifier::new_unwrap(oid),
        parameters: null_params.then(|| Any::from(Null)),
    }
}

fn identity(name: &'static str, alg: SigningAlg, der: Vec<u8>, key_pem: String) -> Identity {
    Identity {
        name,
        alg,
        cert_der_len: der.len(),
        cert_pem: cert::cert_to_pem(&der),
        key_pem,
    }
}

macro_rules! ec_identity {
    ($name:expr, $alg:expr, $curve:ident, $curve_oid:expr, $sig_oid:expr, $codec:expr) => {{
        use $curve::ecdsa::signature::Signer;
        use $curve::elliptic_curve::sec1::ToEncodedPoint;
        use $curve::pkcs8::{EncodePrivateKey, LineEnding};
        let secret = $curve::SecretKey::random(&mut OsRng);
        let key_pem = secret.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();
        let public = secret.public_key();
        let sk = $curve::ecdsa::SigningKey::from_bytes(&secret.to_bytes()).unwrap();
        let spki = SubjectPublicKeyInfoOwned {
            algorithm: AlgorithmIdentifierOwned {
                oid: ObjectIdentifier::new_unwrap("1.2.840.10045.2.1"),
                parameters: Some(Any::from(&ObjectIdentifier::new_unwrap($curve_oid))),
            },
            subject_public_key: BitString::from_bytes(public.to_encoded_point(false).as_bytes())
                .unwrap(),
        };
        let did = did_key($codec, public.to_encoded_point(true).as_bytes());
        let der =
            cert::generate_cert_for_spki(spki, alg_id($sig_oid, false), &did, Some(ORG), |tbs| {
                let sig: $curve::ecdsa::Signature = sk.sign(tbs);
                Ok(sig.to_der().as_bytes().to_vec())
            })
            .unwrap();
        identity($name, $alg, der, key_pem)
    }};
}

macro_rules! rsa_identity {
    ($name:expr, $alg:expr, $bits:expr) => {{
        use rsa::pkcs1::EncodeRsaPublicKey;
        use rsa::pkcs8::{EncodePrivateKey, LineEnding};
        use rsa::signature::{SignatureEncoding, Signer};
        let key = rsa::RsaPrivateKey::new(&mut OsRng, $bits).unwrap();
        let key_pem = key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();
        let pk = key
            .to_public_key()
            .to_pkcs1_der()
            .unwrap()
            .as_bytes()
            .to_vec();
        let spki = SubjectPublicKeyInfoOwned {
            algorithm: alg_id("1.2.840.113549.1.1.1", true),
            subject_public_key: BitString::from_bytes(&pk).unwrap(),
        };
        let sk = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(key);
        let der = cert::generate_cert_for_spki(
            spki,
            alg_id("1.2.840.113549.1.1.11", true),
            &did_key(0x1205, &pk),
            Some(ORG),
            |tbs| Ok(sk.sign(tbs).to_vec()),
        )
        .unwrap();
        identity($name, $alg, der, key_pem)
    }};
}

fn ed25519_identity() -> Identity {
    use ed25519_dalek::Signer;
    use ed25519_dalek::pkcs8::{EncodePrivateKey, spki::der::pem::LineEnding};
    let sk = ed25519_dalek::SigningKey::generate(&mut OsRng);
    let key_pem = sk.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();
    let pk = sk.verifying_key().to_bytes();
    let spki = SubjectPublicKeyInfoOwned {
        algorithm: alg_id("1.3.101.112", false),
        subject_public_key: BitString::from_bytes(&pk).unwrap(),
    };
    let der = cert::generate_cert_for_spki(
        spki,
        alg_id("1.3.101.112", false),
        &did_key(0xed, &pk),
        Some(ORG),
        |tbs| Ok(sk.sign(tbs).to_bytes().to_vec()),
    )
    .unwrap();
    identity("Ed25519", SigningAlg::Ed25519, der, key_pem)
}

fn es256k_identity() -> Identity {
    let key = cert::generate_key();
    let der = cert::generate_cert(&key, None, Some(ORG)).unwrap();
    identity(
        "ES256K",
        SigningAlg::Es256K,
        der,
        cert::key_to_pem(&key).unwrap(),
    )
}

/// `cn` overrides the default did:key CN (an ML-DSA did:key is ~1.8-3.5 KB, stored twice).
fn mldsa_identity(name: &'static str, alg: SigningAlg, cn: Option<&str>) -> Identity {
    let key_pem = cert::generate_mldsa_key(alg).unwrap();
    let der = cert::generate_mldsa_cert(&key_pem, alg, cn, Some(ORG)).unwrap();
    identity(name, alg, der, key_pem)
}

/// Per GoP: each track's signed canonical segment bytes, and the GoP duration.
fn signed_gops(output: &[u8]) -> Vec<(Vec<Vec<u8>>, u64)> {
    serde_cbor::Deserializer::from_slice(output)
        .into_iter::<Value>()
        .filter_map(|v| {
            let Value::Map(m) = v.unwrap() else {
                return None;
            };
            if m.get(&Value::Text("type".into())) != Some(&Value::Text("signed-segment".into())) {
                return None;
            }
            let Some(Value::Map(tracks)) = m.get(&Value::Text("tracks".into())) else {
                return None;
            };
            let Some(Value::Integer(dur)) = m.get(&Value::Text("duration_us".into())) else {
                return None;
            };
            let tracks = tracks
                .values()
                .map(|t| match t {
                    Value::Bytes(b) => b.clone(),
                    _ => panic!("track bytes"),
                })
                .collect();
            Some((tracks, *dur as u64))
        })
        .collect()
}

/// Bytes of zero padding c2pa inserted into the COSE unprotected "pad"/"pad2" headers.
fn cose_padding(prefix: &[u8]) -> usize {
    let mut total = 0;
    for key in [&b"\x63pad"[..], &b"\x64pad2"[..]] {
        let mut i = 0;
        while let Some(pos) = prefix[i..].windows(key.len()).position(|w| w == key) {
            let at = i + pos + key.len();
            let len = match prefix.get(at) {
                Some(b) if (0x40..0x58).contains(b) => Some((*b - 0x40) as usize),
                Some(0x58) => prefix.get(at + 1).map(|b| *b as usize),
                Some(0x59) => prefix
                    .get(at + 1..at + 3)
                    .map(|b| u16::from_be_bytes([b[0], b[1]]) as usize),
                Some(0x5a) => prefix
                    .get(at + 1..at + 5)
                    .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize),
                _ => None,
            };
            total += len.unwrap_or(0);
            i = at;
        }
    }
    total
}

fn sign(input: &[u8], signer: &SignerKey) -> Vec<u8> {
    let mut out = Vec::new();
    sign_segment_stream(
        &mut Cursor::new(input),
        &mut out,
        signer,
        MANIFEST,
        MANIFEST,
        Default::default(),
    )
    .unwrap();
    out
}

fn assert_valid(gop: &[u8], name: &str) {
    let v: serde_json::Value = serde_json::from_str(&verify_segments(gop).unwrap()).unwrap();
    for seg in v["segments"].as_array().unwrap() {
        let failures = &seg["validation_results"]["activeManifest"]["failure"];
        assert!(
            seg["validation_state"] != "Invalid"
                && (failures.is_null() || failures.as_array().is_some_and(Vec::is_empty)),
            "{name}: {seg}"
        );
    }
}

pub fn run(input: &[u8], budget: Duration) {
    let t = Instant::now();
    let ids = vec![
        es256k_identity(),
        ec_identity!(
            "ES256",
            SigningAlg::Es256,
            p256,
            "1.2.840.10045.3.1.7",
            "1.2.840.10045.4.3.2",
            0x1200
        ),
        ec_identity!(
            "ES384",
            SigningAlg::Es384,
            p384,
            "1.3.132.0.34",
            "1.2.840.10045.4.3.3",
            0x1201
        ),
        ec_identity!(
            "ES512",
            SigningAlg::Es512,
            p521,
            "1.3.132.0.35",
            "1.2.840.10045.4.3.4",
            0x1202
        ),
        ed25519_identity(),
        rsa_identity!("PS256", SigningAlg::Ps256, 2048),
        rsa_identity!("PS384", SigningAlg::Ps384, 3072),
        rsa_identity!("PS512", SigningAlg::Ps512, 4096),
        mldsa_identity("ML-DSA-44", SigningAlg::MlDsa44, None),
        mldsa_identity("ML-DSA-65", SigningAlg::MlDsa65, None),
        mldsa_identity("ML-DSA-87", SigningAlg::MlDsa87, None),
        mldsa_identity("ML-DSA-44 did:plc CN", SigningAlg::MlDsa44, Some(PLC)),
        mldsa_identity("ML-DSA-65 did:plc CN", SigningAlg::MlDsa65, Some(PLC)),
        mldsa_identity("ML-DSA-87 did:plc CN", SigningAlg::MlDsa87, Some(PLC)),
    ];
    eprintln!("identities generated in {:?}", t.elapsed());

    // Segmentation alone, to separate muxl framing cost from c2pa signing.
    let (seg_t, _) = measure(budget, |_| {
        let mut s = muxl::Segmenter::with_options(Default::default());
        let mut n = 0;
        for chunk in input.chunks(64 * 1024) {
            n += s.feed(chunk).unwrap().len();
        }
        n += s.flush().unwrap().len();
        std::hint::black_box(n);
    });

    println!(
        "alg,cert_der,track_segments_per_gop,prefix_bytes,pad_bytes,intrinsic_bytes,gop_overhead_bytes,gop_overhead_intrinsic,overhead_kbps,overhead_kbps_intrinsic,sign_ms_per_gop,verify_ms_per_gop,sign_iters,verify_iters"
    );
    let mut first = true;
    for id in &ids {
        let signer =
            SignerKey::from_pem_bytes(id.cert_pem.as_bytes(), id.key_pem.as_bytes(), id.alg);
        let gops = signed_gops(&sign(input, &signer));
        assert!(!gops.is_empty(), "{}: no GoPs", id.name);
        let concat: Vec<Vec<u8>> = gops.iter().map(|(t, _)| t.concat()).collect();
        for g in &concat {
            assert_valid(g, id.name);
        }
        if first {
            let segs = gops.len();
            eprintln!(
                "fixture: {segs} GoPs, segmentation alone {} us/GoP",
                us(seg_t / segs as u32)
            );
            first = false;
        }

        let (tracks, dur_us) = &gops[0];
        let prefix = u32::from_be_bytes(tracks[0][..4].try_into().unwrap()) as usize;
        let pad = cose_padding(&tracks[0][..prefix]);
        let n_tracks = tracks.len();
        let kbps = |bytes: usize| bytes as f64 * 8.0 / (*dur_us as f64 / 1e6) / 1000.0;

        let (st, sn) = measure(budget, |_| drop(std::hint::black_box(sign(input, &signer))));
        let (vt, vn) = measure(budget, |i| {
            verify_segments(std::hint::black_box(&concat[i % concat.len()])).unwrap();
        });
        let ms = |d: Duration| format!("{:.3}", d.as_secs_f64() * 1e3);
        println!(
            "{},{},{},{},{},{},{},{},{:.1},{:.1},{},{},{},{}",
            id.name,
            id.cert_der_len,
            n_tracks,
            prefix,
            pad,
            prefix - pad,
            prefix * n_tracks,
            (prefix - pad) * n_tracks,
            kbps(prefix * n_tracks),
            kbps((prefix - pad) * n_tracks),
            ms(st / gops.len() as u32),
            ms(vt),
            sn,
            vn
        );
    }
}
