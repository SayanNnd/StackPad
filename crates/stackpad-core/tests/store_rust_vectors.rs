use argon2::{Algorithm, Argon2, Block, Params, Version};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde_json::{Value, json};
use std::fs;
use zeroize::Zeroizing;

const PASSPHRASE: &[u8] = b"synthetic-r7-passphrase";
const SALT: [u8; 16] = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
];
const KEY_HEX: &str = "fb648b5dd8ca280d90682a1f7e688bba08f64c07323aa33e84d24f8be6500974";
const PROJECT_ID: &str = "prøject-雪";
const INSTANCE_ID: &str = "实例-é";
const ENV_PLAINTEXT: &[u8] = br#"{"API_TOKEN":"synthetic-not-a-secret","EMPTY":""}"#;
const PREFIX: &[u8] = b"StackPad\0environment\0v1\0";
const VERIFIER: &[u8] = b"StackPad vault verifier v1";
const VERIFIER_AAD: &[u8] = b"StackPad verifier v1";

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(DIGITS[(byte >> 4) as usize] as char);
        output.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    output
}

fn nonce(start: u8) -> [u8; 24] {
    std::array::from_fn(|index| start.wrapping_add(index as u8))
}

fn aad(project: &str, instance: &str) -> Vec<u8> {
    let mut bytes = PREFIX.to_vec();
    for id in [project, instance] {
        let utf8 = id.as_bytes();
        bytes.extend_from_slice(&(utf8.len() as u64).to_be_bytes());
        bytes.extend_from_slice(utf8);
    }
    bytes
}

fn record(
    cipher: &XChaCha20Poly1305,
    plaintext: &[u8],
    associated_data: &[u8],
    nonce: &[u8; 24],
) -> Value {
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad: associated_data,
            },
        )
        .unwrap();
    json!({"nonce": hex(nonce), "ciphertext": hex(&ciphertext)})
}

#[test]
fn rust_crypto_matches_legacy_vector_and_writes_cpp_reader_artifact() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/r7_cpp_vault_v1.json")).unwrap();

    // The C++ literal length includes embedded NULs but excludes its final terminator.
    let associated_data = aad(PROJECT_ID, INSTANCE_ID);
    assert_eq!(PREFIX.len(), 24);
    assert_eq!(associated_data.len(), 61);
    assert_eq!(
        hex(&associated_data),
        "537461636b50616400656e7669726f6e6d656e7400763100000000000000000c7072c3b86a6563742de99baa0000000000000009e5ae9ee4be8b2dc3a9"
    );

    let params = Params::new(65_536, 2, 1, Some(32)).unwrap();
    let block_count = params.block_count();
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut work = Zeroizing::new(Vec::<Block>::new());
    work.try_reserve_exact(block_count).unwrap();
    work.resize_with(block_count, Block::default);
    let mut key = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into_with_memory(PASSPHRASE, &SALT, &mut *key, &mut *work)
        .unwrap();
    assert_eq!(hex(&*key), KEY_HEX);
    assert_eq!(fixture["vault"]["salt"], hex(&SALT));

    let cipher = XChaCha20Poly1305::new((&*key).into());
    let legacy_verifier = record(&cipher, VERIFIER, VERIFIER_AAD, &nonce(0));
    assert_eq!(fixture["vault"]["verifier"], legacy_verifier);
    let legacy_environment = record(&cipher, ENV_PLAINTEXT, &associated_data, &nonce(24));
    assert_eq!(
        fixture["projects"][0]["environments"][INSTANCE_ID],
        legacy_environment
    );

    // Unique fixed reverse-vector nonces; deterministic entropy remains test-local.
    let verifier = record(&cipher, VERIFIER, VERIFIER_AAD, &nonce(64));
    let environment = record(&cipher, ENV_PLAINTEXT, &associated_data, &nonce(88));
    let document = json!({
        "schemaVersion": 1,
        "vault": {
            "algorithm": "argon2id13",
            "opslimit": 2,
            "memlimit": 67108864u64,
            "salt": hex(&SALT),
            "verifier": verifier
        },
        "projects": [{
            "metadata": {
                "id": PROJECT_ID,
                "name": "Synthetic",
                "root": "C:/synthetic",
                "lastRun": 1700000000,
                "instances": [{
                    "id": INSTANCE_ID,
                    "name": "開発",
                    "workingDir": "C:/synthetic",
                    "stack": 1,
                    "executable": "node.exe",
                    "args": [],
                    "flags": [],
                    "manualUrl": null
                }]
            },
            "environments": {INSTANCE_ID: environment}
        }]
    });

    let rust_vault = &document["vault"];
    let verifier_record = &rust_vault["verifier"];
    let verifier_nonce: [u8; 24] = (0..24)
        .map(|i| i + 64)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let verifier_ciphertext = hex_decode(verifier_record["ciphertext"].as_str().unwrap());
    assert_eq!(
        cipher
            .decrypt(
                XNonce::from_slice(&verifier_nonce),
                Payload {
                    msg: &verifier_ciphertext,
                    aad: VERIFIER_AAD,
                }
            )
            .unwrap(),
        VERIFIER
    );
    let env_record = &document["projects"][0]["environments"][INSTANCE_ID];
    let env_nonce: [u8; 24] = (0..24)
        .map(|i| i + 88)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let env_ciphertext = hex_decode(env_record["ciphertext"].as_str().unwrap());
    assert_eq!(
        cipher
            .decrypt(
                XNonce::from_slice(&env_nonce),
                Payload {
                    msg: &env_ciphertext,
                    aad: &associated_data,
                }
            )
            .unwrap(),
        ENV_PLAINTEXT
    );

    if let Some(artifact) = std::env::var_os("STACKPAD_R7_VECTOR_OUTPUT") {
        fs::write(artifact, serde_json::to_vec(&document).unwrap()).unwrap();
    }
}

fn hex_decode(value: &str) -> Vec<u8> {
    value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let digit = |byte| match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                _ => panic!("invalid fixed vector hex"),
            };
            digit(pair[0]) * 16 + digit(pair[1])
        })
        .collect()
}
