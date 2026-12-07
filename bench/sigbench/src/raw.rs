//! Raw primitives: keygen / sign / verify / sizes for every C2PA-allowed algorithm
//! plus ES256K and non-C2PA PQ references. Verify decodes the public key each
//! call, as the s2pa validators do.

use std::hint::black_box;
use std::time::{Duration, Instant};

use rand::RngCore;
use rand::rngs::OsRng;

struct Case {
    name: &'static str,
    c2pa: bool,
    pk: Vec<u8>,
    sign: Box<dyn Fn(&[u8]) -> Vec<u8>>,
    verify: Box<dyn Fn(&[u8], &[u8], &[u8]) -> bool>,
}

fn seed32() -> [u8; 32] {
    let mut s = [0u8; 32];
    OsRng.fill_bytes(&mut s);
    s
}

macro_rules! ecdsa_case {
    ($name:expr, $curve:ident) => {{
        use $curve::ecdsa::signature::{Signer, Verifier};
        let sk = $curve::ecdsa::SigningKey::random(&mut OsRng);
        let pk = $curve::ecdsa::VerifyingKey::from(&sk)
            .to_encoded_point(false)
            .as_bytes()
            .to_vec();
        Case {
            name: $name,
            c2pa: true,
            pk,
            sign: Box::new(move |m| {
                let s: $curve::ecdsa::Signature = sk.sign(m);
                s.to_bytes().to_vec()
            }),
            verify: Box::new(|pk, m, s| {
                let vk = $curve::ecdsa::VerifyingKey::from_sec1_bytes(pk).unwrap();
                let sig = $curve::ecdsa::Signature::from_slice(s).unwrap();
                vk.verify(m, &sig).is_ok()
            }),
        }
    }};
}

fn ed25519_case() -> Case {
    use ed25519_dalek::{Signer, Verifier};
    let sk = ed25519_dalek::SigningKey::from_bytes(&seed32());
    let pk = sk.verifying_key().to_bytes().to_vec();
    Case {
        name: "Ed25519",
        c2pa: true,
        pk,
        sign: Box::new(move |m| sk.sign(m).to_bytes().to_vec()),
        verify: Box::new(|pk, m, s| {
            let vk = ed25519_dalek::VerifyingKey::from_bytes(pk.try_into().unwrap()).unwrap();
            vk.verify(m, &ed25519_dalek::Signature::from_slice(s).unwrap())
                .is_ok()
        }),
    }
}

macro_rules! rsa_case {
    ($name:expr, $bits:expr, $hash:ty) => {{
        use rsa::pkcs1::{DecodeRsaPublicKey, EncodeRsaPublicKey};
        use rsa::signature::{RandomizedSigner, SignatureEncoding, Verifier};
        let key = rsa::RsaPrivateKey::new(&mut OsRng, $bits).unwrap();
        let pk = key
            .to_public_key()
            .to_pkcs1_der()
            .unwrap()
            .as_bytes()
            .to_vec();
        let sk = rsa::pss::SigningKey::<$hash>::new(key);
        Case {
            name: $name,
            c2pa: true,
            pk,
            sign: Box::new(move |m| sk.sign_with_rng(&mut OsRng, m).to_vec()),
            verify: Box::new(|pk, m, s| {
                let vk = rsa::pss::VerifyingKey::<$hash>::new(
                    rsa::RsaPublicKey::from_pkcs1_der(pk).unwrap(),
                );
                vk.verify(m, &rsa::pss::Signature::try_from(s).unwrap())
                    .is_ok()
            }),
        }
    }};
}

macro_rules! mldsa_case {
    ($name:expr, $p:ty) => {{
        use ml_dsa::{EncodedVerifyingKey, Keypair, Signer, Verifier};
        let sk = ml_dsa::SigningKey::<$p>::from_seed(&seed32().into());
        let pk = sk.verifying_key().encode().to_vec();
        Case {
            name: $name,
            c2pa: true,
            pk,
            sign: Box::new(move |m| sk.sign(m).encode().to_vec()),
            verify: Box::new(|pk, m, s| {
                let enc = EncodedVerifyingKey::<$p>::try_from(pk).unwrap();
                let vk = ml_dsa::VerifyingKey::<$p>::decode(&enc);
                let sig = ml_dsa::Signature::<$p>::try_from(s).unwrap();
                vk.verify(m, &sig).is_ok()
            }),
        }
    }};
}

macro_rules! slhdsa_case {
    ($name:expr, $p:ty, $n:expr) => {{
        use slh_dsa::signature::{Keypair, Signer, Verifier};
        let n = $n;
        let (a, b, c) = (seed32(), seed32(), seed32());
        let sk = slh_dsa::SigningKey::<$p>::slh_keygen_internal(&a[..n], &b[..n], &c[..n]);
        let pk = sk.verifying_key().to_bytes().to_vec();
        Case {
            name: $name,
            c2pa: false,
            pk,
            sign: Box::new(move |m| sk.sign(m).to_vec()),
            verify: Box::new(|pk, m, s| {
                let vk = slh_dsa::VerifyingKey::<$p>::try_from(pk).unwrap();
                vk.verify(m, &slh_dsa::Signature::<$p>::try_from(s).unwrap())
                    .is_ok()
            }),
        }
    }};
}

fn fndsa_case() -> Case {
    use fn_dsa::{
        DOMAIN_NONE, FN_DSA_LOGN_512, HASH_ID_RAW, KeyPairGenerator, KeyPairGeneratorStandard,
        SigningKey, SigningKeyStandard, VerifyingKey, VerifyingKeyStandard, sign_key_size,
        signature_size, vrfy_key_size,
    };
    let mut kg = KeyPairGeneratorStandard::default();
    let mut skb = vec![0u8; sign_key_size(FN_DSA_LOGN_512)];
    let mut vkb = vec![0u8; vrfy_key_size(FN_DSA_LOGN_512)];
    kg.keygen(FN_DSA_LOGN_512, &mut OsRng, &mut skb, &mut vkb);
    let sk = std::cell::RefCell::new(SigningKeyStandard::decode(&skb).unwrap());
    Case {
        name: "FN-DSA-512",
        c2pa: false,
        pk: vkb,
        sign: Box::new(move |m| {
            let mut sig = vec![0u8; signature_size(FN_DSA_LOGN_512)];
            sk.borrow_mut()
                .sign(&mut OsRng, &DOMAIN_NONE, &HASH_ID_RAW, m, &mut sig);
            sig
        }),
        verify: Box::new(|pk, m, s| {
            VerifyingKeyStandard::decode(pk)
                .unwrap()
                .verify(s, &DOMAIN_NONE, &HASH_ID_RAW, m)
        }),
    }
}

/// Keygen closures, kept separate so expensive RSA keygen can be capped.
fn keygens() -> Vec<(&'static str, Box<dyn Fn()>)> {
    vec![
        (
            "ES256K",
            Box::new(|| drop(black_box(k256::ecdsa::SigningKey::random(&mut OsRng)))),
        ),
        (
            "ES256",
            Box::new(|| drop(black_box(p256::ecdsa::SigningKey::random(&mut OsRng)))),
        ),
        (
            "ES384",
            Box::new(|| drop(black_box(p384::ecdsa::SigningKey::random(&mut OsRng)))),
        ),
        (
            "ES512",
            Box::new(|| drop(black_box(p521::ecdsa::SigningKey::random(&mut OsRng)))),
        ),
        (
            "Ed25519",
            Box::new(|| {
                _ = black_box(ed25519_dalek::SigningKey::from_bytes(&seed32()).verifying_key())
            }),
        ),
        (
            "PS256",
            Box::new(|| {
                drop(black_box(
                    rsa::RsaPrivateKey::new(&mut OsRng, 2048).unwrap(),
                ))
            }),
        ),
        (
            "PS384",
            Box::new(|| {
                drop(black_box(
                    rsa::RsaPrivateKey::new(&mut OsRng, 3072).unwrap(),
                ))
            }),
        ),
        (
            "PS512",
            Box::new(|| {
                drop(black_box(
                    rsa::RsaPrivateKey::new(&mut OsRng, 4096).unwrap(),
                ))
            }),
        ),
        (
            "ML-DSA-44",
            Box::new(|| {
                drop(black_box(ml_dsa::SigningKey::<ml_dsa::MlDsa44>::from_seed(
                    &seed32().into(),
                )))
            }),
        ),
        (
            "ML-DSA-65",
            Box::new(|| {
                drop(black_box(ml_dsa::SigningKey::<ml_dsa::MlDsa65>::from_seed(
                    &seed32().into(),
                )))
            }),
        ),
        (
            "ML-DSA-87",
            Box::new(|| {
                drop(black_box(ml_dsa::SigningKey::<ml_dsa::MlDsa87>::from_seed(
                    &seed32().into(),
                )))
            }),
        ),
    ]
}

/// Mean wall time per call; runs until `budget` elapses (min 5, max 5000 iters).
/// `f` gets the iteration index so callers can cycle distinct inputs.
pub fn measure(budget: Duration, mut f: impl FnMut(usize)) -> (Duration, usize) {
    f(0);
    let start = Instant::now();
    let mut n = 0;
    while n < 5 || (start.elapsed() < budget && n < 5000) {
        f(n);
        n += 1;
    }
    (start.elapsed() / n as u32, n)
}

pub fn us(d: Duration) -> String {
    format!("{:.1}", d.as_secs_f64() * 1e6)
}

pub fn run(budget: Duration) {
    let skip_keygen = std::env::var("SIGBENCH_NO_KEYGEN").is_ok();
    // Representative of a COSE Sig_structure: claim CBOR + protected header (with x5chain).
    // ML-DSA/FN-DSA signing cost varies per message (rejection sampling), so cycle 64.
    let msgs: Vec<Vec<u8>> = (0..64)
        .map(|_| {
            let mut m = vec![0u8; 4096];
            OsRng.fill_bytes(&mut m);
            m
        })
        .collect();
    let msg = &msgs[0];

    let cases: Vec<Case> = vec![
        ecdsa_case!("ES256K", k256),
        ecdsa_case!("ES256", p256),
        ecdsa_case!("ES384", p384),
        ecdsa_case!("ES512", p521),
        ed25519_case(),
        rsa_case!("PS256", 2048, sha2::Sha256),
        rsa_case!("PS384", 3072, sha2::Sha384),
        rsa_case!("PS512", 4096, sha2::Sha512),
        mldsa_case!("ML-DSA-44", ml_dsa::MlDsa44),
        mldsa_case!("ML-DSA-65", ml_dsa::MlDsa65),
        mldsa_case!("ML-DSA-87", ml_dsa::MlDsa87),
        slhdsa_case!("SLH-DSA-SHA2-128s", slh_dsa::Sha2_128s, 16),
        slhdsa_case!("SLH-DSA-SHA2-128f", slh_dsa::Sha2_128f, 16),
        fndsa_case(),
    ];
    let kg = keygens();

    println!("alg,c2pa,pk_bytes,sig_bytes,keygen_us,sign_us,verify_us,sign_iters,verify_iters");
    for c in &cases {
        let sig = (c.sign)(msg);
        let sigs: Vec<Vec<u8>> = msgs[..8].iter().map(|m| (c.sign)(m)).collect();
        assert!(
            (c.verify)(&c.pk, &msg, &sig),
            "{} self-verify failed",
            c.name
        );
        let mut bad = sig.clone();
        bad[sig.len() / 2] ^= 1;
        assert!(
            !(c.verify)(&c.pk, &msg, &bad),
            "{} accepted tampered sig",
            c.name
        );

        let keygen = if skip_keygen {
            String::new()
        } else {
            kg.iter()
                .find(|(n, _)| *n == c.name)
                .map(|(n, f)| {
                    let b = if n.starts_with("PS") {
                        Duration::from_millis(1)
                    } else {
                        budget
                    };
                    us(measure(b, |_| f()).0)
                })
                .unwrap_or_default()
        };
        let (s, sn) = measure(budget, |i| {
            drop(black_box((c.sign)(black_box(&msgs[i % 64]))))
        });
        let (v, vn) = measure(budget, |i| {
            assert!((c.verify)(black_box(&c.pk), &msgs[i % 8], &sigs[i % 8]))
        });
        println!(
            "{},{},{},{},{},{},{},{},{}",
            c.name,
            c.c2pa,
            c.pk.len(),
            sig.len(),
            keygen,
            us(s),
            us(v),
            sn,
            vn
        );
    }
}
