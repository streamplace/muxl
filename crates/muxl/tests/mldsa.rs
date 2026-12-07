use std::io::Cursor;
use std::path::PathBuf;

use der::{Decode, Encode};
use muxl_sign::{SignerKey, SigningAlg, cert, sign_segment_stream, verify_segments};
use serde_cbor::Value;
use x509_cert::Certificate;

const MANIFEST: &str =
    r#"{"assertions":[{"label":"c2pa.actions","data":{"actions":[{"action":"c2pa.created"}]}}]}"#;

fn tracks(event: &Value) -> Option<&std::collections::BTreeMap<Value, Value>> {
    let Value::Map(fields) = event else {
        return None;
    };
    if fields.get(&Value::Text("type".into())) != Some(&Value::Text("signed-segment".into())) {
        return None;
    }
    match fields.get(&Value::Text("tracks".into())) {
        Some(Value::Map(tracks)) => Some(tracks),
        _ => None,
    }
}

fn verify(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_str(&verify_segments(bytes).expect("verify_segments")).unwrap()
}

#[test]
fn mldsa_stream_round_trip_and_tamper() {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples/fixtures/h264-opus-frag.mp4");
    let input = std::fs::read(fixture).unwrap();
    for alg in [
        SigningAlg::MlDsa44,
        SigningAlg::MlDsa65,
        SigningAlg::MlDsa87,
    ] {
        let pem = cert::generate_mldsa_key(alg).unwrap();
        let der = cert::generate_mldsa_cert(&pem, alg, None, Some("Streamplace")).unwrap();
        let parsed = Certificate::from_der(&der).unwrap();
        assert!(parsed.signature_algorithm.parameters.is_none());
        assert_eq!(parsed.signature_algorithm, parsed.tbs_certificate.signature);
        let spki = &parsed.tbs_certificate.subject_public_key_info;
        assert_eq!(spki.algorithm, parsed.signature_algorithm);
        assert!(
            parsed
                .tbs_certificate
                .subject
                .to_string()
                .contains("did:key:z")
        );
        let signer =
            SignerKey::from_pem_bytes(cert::cert_to_pem(&der).into_bytes(), pem.as_bytes(), alg);
        let mut output = Vec::new();
        sign_segment_stream(
            &mut Cursor::new(&input),
            &mut output,
            &signer,
            MANIFEST,
            MANIFEST,
            Default::default(),
        )
        .unwrap();
        let events: Vec<Value> = serde_cbor::Deserializer::from_slice(&output)
            .into_iter::<Value>()
            .collect::<Result<_, _>>()
            .unwrap();
        let first_tracks = events.iter().find_map(tracks).expect("a signed GoP");
        let mut signed_gop = Vec::new();
        let mut unsigned_size = 0;
        for value in first_tracks.values() {
            let Value::Bytes(bytes) = value else {
                panic!("track bytes")
            };
            let prefix_size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
            unsigned_size += bytes.len() - prefix_size;
            signed_gop.extend_from_slice(bytes);
        }
        let verified = verify(&signed_gop);
        let segments = verified["segments"].as_array().unwrap();
        assert_eq!(segments.len(), first_tracks.len());
        for seg in segments {
            assert_ne!(seg["validation_state"], "Invalid", "{verified}");
            let failures = &seg["validation_results"]["activeManifest"]["failure"];
            assert!(
                failures.is_null() || failures.as_array().is_some_and(Vec::is_empty),
                "{verified}"
            );
        }
        eprintln!(
            "{alg}: PKCS#8 PEM={} leaf DER={} first GoP unsigned={} signed={}",
            pem.len(),
            der.len(),
            unsigned_size,
            signed_gop.len()
        );

        // Mutate media bytes, leaving the box framing and embedded claim intact.
        *signed_gop.last_mut().unwrap() ^= 1;
        let tampered = verify(&signed_gop);
        assert!(
            tampered["segments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|seg| seg["validation_state"] == "Invalid"),
            "{tampered}"
        );

        let wrong = if alg == SigningAlg::MlDsa65 {
            SigningAlg::MlDsa44
        } else {
            SigningAlg::MlDsa65
        };
        assert!(cert::generate_mldsa_cert(&pem, wrong, None, None).is_err());
        let wrong_signer =
            SignerKey::from_pem_bytes(cert::cert_to_pem(&der).into_bytes(), pem.as_bytes(), wrong);
        assert!(
            sign_segment_stream(
                &mut Cursor::new(&input),
                &mut Vec::new(),
                &wrong_signer,
                MANIFEST,
                MANIFEST,
                Default::default()
            )
            .is_err()
        );

        // The certificate itself is signed with pure, deterministic ML-DSA.
        macro_rules! verify_cert {
            ($params:ty) => {{
                use ml_dsa::{Keypair, Signer, Verifier, pkcs8::DecodePrivateKey};
                let (_, doc) = k256::pkcs8::SecretDocument::from_pem(&pem).unwrap();
                let key = ml_dsa::SigningKey::<$params>::from_pkcs8_der(doc.as_bytes()).unwrap();
                let tbs = parsed.tbs_certificate.to_der().unwrap();
                let sig: ml_dsa::Signature<$params> = key.sign(&tbs);
                assert_eq!(sig.encode().as_slice(), parsed.signature.raw_bytes());
                key.verifying_key().verify(&tbs, &sig).unwrap();
            }};
        }
        match alg {
            SigningAlg::MlDsa44 => verify_cert!(ml_dsa::MlDsa44),
            SigningAlg::MlDsa65 => verify_cert!(ml_dsa::MlDsa65),
            SigningAlg::MlDsa87 => verify_cert!(ml_dsa::MlDsa87),
            _ => unreachable!(),
        }
    }
}
