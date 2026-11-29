//! Offline-only Mainnet HTLC transaction preparation. Reads test keys on stdin.
//! Its output contains a claim preimage and must be saved in an owner-only file.

use ripemd::Ripemd160;
use secp256k1::{Message, PublicKey, SecretKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{io::{self, Read}, sync::Arc};
use zebra_chain::{
    block::Height,
    parameters::NetworkUpgrade,
    serialization::{ZcashDeserializeInto, ZcashSerialize},
    transaction::{self, HashType, LockTime, SigHasher, Transaction},
    transparent::{self, Output, Script},
};
use zebra_script::CachedFfiTransaction;

const BRANCH_ID: u32 = 0x5bc6_8392;
const FEE: u64 = 10_000;
const MAINNET_GENESIS: &str = "050bf7476db81684aeb38337fc931bd8bc4480fde43fb0a14fef172f85c5c323";

fn push(data: &[u8], target: &mut Vec<u8>) {
    if data.len() <= 75 { target.push(data.len() as u8); }
    else { assert!(data.len() < 256); target.extend_from_slice(&[0x4c, data.len() as u8]); }
    target.extend_from_slice(data);
}

fn p2pkh(pubkey: &PublicKey) -> Vec<u8> {
    let hash: [u8; 20] = Ripemd160::digest(Sha256::digest(pubkey.serialize())).into();
    let mut script = vec![0x76, 0xa9, 0x14];
    script.extend_from_slice(&hash);
    script.extend_from_slice(&[0x88, 0xac]);
    script
}

fn p2sh(redeem: &[u8]) -> Vec<u8> {
    let hash: [u8; 20] = Ripemd160::digest(Sha256::digest(redeem)).into();
    let mut script = vec![0xa9, 0x14];
    script.extend_from_slice(&hash);
    script.push(0x87);
    script
}

fn redeem(hash: &[u8; 32], maker: &PublicKey, taker: &PublicKey, refund_height: u32) -> Vec<u8> {
    let mut script = vec![0x63, 0xa8];
    push(hash, &mut script);
    script.push(0x88);
    push(&maker.serialize(), &mut script);
    script.extend_from_slice(&[0xac, 0x67]);
    let mut height_bytes = refund_height.to_le_bytes().to_vec();
    while height_bytes.last() == Some(&0) { height_bytes.pop(); }
    if height_bytes.last().is_some_and(|byte| byte & 0x80 != 0) { height_bytes.push(0); }
    push(&height_bytes, &mut script);
    script.extend_from_slice(&[0xb1, 0x75]);
    push(&taker.serialize(), &mut script);
    script.extend_from_slice(&[0xac, 0x68]);
    script
}

fn tx(input: transparent::Input, outputs: Vec<Output>, lock_height: u32, expiry: u32) -> Transaction {
    let template = Transaction::test_v6(
        NetworkUpgrade::Nu7, vec![input], outputs,
        LockTime::Height(Height(lock_height)), Height(expiry),
    );
    let mut bytes = template.zcash_serialize_to_vec().unwrap();
    bytes[8..12].copy_from_slice(&BRANCH_ID.to_le_bytes());
    bytes.as_slice().zcash_deserialize_into().unwrap()
}

fn input(hash: transaction::Hash, index: u32, unlock: &[u8]) -> transparent::Input {
    transparent::Input::PrevOut {
        outpoint: transparent::OutPoint { hash, index },
        unlock_script: Script::new(unlock),
        sequence: u32::MAX - 1,
    }
}

fn output(value: u64, script: &[u8]) -> Output {
    Output { value: value.try_into().unwrap(), lock_script: Script::new(script) }
}

fn sign(
    prev_hash: transaction::Hash, index: u32, prior: Output,
    outputs: Vec<Output>, lock_height: u32, expiry: u32,
    signing_script: &[u8], signer: &SecretKey, branch_data: Option<(&[u8], &[u8])>,
) -> Transaction {
    let placeholder = tx(input(prev_hash, index, &[]), outputs.clone(), lock_height, expiry);
    let sighash = SigHasher::new(&placeholder, NetworkUpgrade::Nu7, Arc::new(vec![prior.clone()]))
        .unwrap().sighash(HashType::ALL, Some((0, signing_script.to_vec())));
    let signature = secp256k1::ecdsa::sign(Message::from_digest(*sighash.as_ref()), signer);
    let mut sig = signature.serialize_der().to_vec();
    sig.push(1);
    let mut unlock = Vec::new();
    push(&sig, &mut unlock);
    match branch_data {
        Some((redeem_script, secret)) if !secret.is_empty() => {
            push(secret, &mut unlock);
            unlock.push(0x51);
            push(redeem_script, &mut unlock);
        }
        Some((redeem_script, _)) => {
            unlock.push(0x00);
            push(redeem_script, &mut unlock);
        }
        None => push(&PublicKey::from_secret_key(signer).serialize(), &mut unlock),
    }
    let signed = tx(input(prev_hash, index, &unlock), outputs, lock_height, expiry);
    CachedFfiTransaction::new(Arc::new(signed.clone()), Arc::new(vec![prior]), NetworkUpgrade::Nu7)
        .unwrap().is_valid(0).unwrap();
    signed
}

fn field<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_else(|| panic!("missing {name}"))
}

fn unsigned(value: &Value, name: &str) -> u64 {
    value[name].as_u64().unwrap_or_else(|| panic!("missing {name}"))
}

fn main() {
    let mut input_json = String::new();
    io::stdin().read_to_string(&mut input_json).unwrap();
    let request: Value = serde_json::from_str(&input_json).unwrap();
    assert_eq!(field(&request, "network"), "catecash-mainnet");
    assert_eq!(field(&request, "genesis_hex"), MAINNET_GENESIS);
    if request["action"] == "verify_signed_pair" {
        let funding_bytes = hex::decode(field(&request, "funding_hex")).unwrap();
        let refund_bytes = hex::decode(field(&request, "refund_hex")).unwrap();
        let funding: Transaction = funding_bytes.as_slice().zcash_deserialize_into().unwrap();
        let refund: Transaction = refund_bytes.as_slice().zcash_deserialize_into().unwrap();
        let source = output(unsigned(&request, "prior_value"), &hex::decode(field(&request, "prior_script_hex")).unwrap());
        CachedFfiTransaction::new(Arc::new(funding.clone()), Arc::new(vec![source]), NetworkUpgrade::Nu7)
            .unwrap().is_valid(0).unwrap();
        let lock = funding.outputs().first().unwrap().clone();
        CachedFfiTransaction::new(Arc::new(refund.clone()), Arc::new(vec![lock]), NetworkUpgrade::Nu7)
            .unwrap().is_valid(0).unwrap();
        println!("{}", json!({"funding_txid":funding.hash().to_string(),"refund_txid":refund.hash().to_string(),"signatures_valid":true}));
        return;
    }
    let key_bytes: [u8; 32] = hex::decode(field(&request, "secret_hex")).unwrap().try_into().unwrap();
    let taker = SecretKey::from_secret_bytes(key_bytes).unwrap();
    let maker_bytes: [u8; 32] = hex::decode(field(&request, "maker_secret_hex")).unwrap().try_into().unwrap();
    let maker = SecretKey::from_secret_bytes(maker_bytes).unwrap();
    let maker_pubkey = PublicKey::from_secret_key(&maker);
    let taker_pubkey = PublicKey::from_secret_key(&taker);
    if request["action"] == "identity" {
        println!("{}", json!({
            "maker_cate_claim_key_hex": hex::encode(maker_pubkey.serialize()),
            "taker_cate_refund_key_hex": hex::encode(taker_pubkey.serialize()),
        }));
        return;
    }
    let taker_script = p2pkh(&PublicKey::from_secret_key(&taker));
    let maker_script = p2pkh(&PublicKey::from_secret_key(&maker));
    let tip = unsigned(&request, "tip_height") as u32;
    let refund_height = unsigned(&request, "refund_height") as u32;
    let tx_expiry_height = unsigned(&request, "tx_expiry_height") as u32;
    let lock_amount = unsigned(&request, "cate_atoms");
    assert!(tip >= 1 && refund_height >= tip + 10 && tx_expiry_height >= refund_height + 100);
    assert!(lock_amount >= 1_000_000 && lock_amount <= 100_000_000);
    let coin = &request["utxo"];
    let prior_script = hex::decode(field(coin, "script_hex")).unwrap();
    assert_eq!(prior_script, taker_script, "UTXO must belong to test key");
    let value: u64 = field(coin, "value").parse().unwrap();
    assert!(value > lock_amount + FEE + 1_000);
    let secret: [u8; 32] = hex::decode(field(&request, "swap_secret_hex")).unwrap().try_into().unwrap();
    let hash: [u8; 32] = Sha256::digest(secret).into();
    let redeem_script = redeem(&hash, &maker_pubkey, &taker_pubkey, refund_height);
    let fund = sign(field(coin, "txid").parse().unwrap(), unsigned(coin, "index") as u32,
        output(value, &prior_script),
        vec![output(lock_amount, &p2sh(&redeem_script)),
            output(value - lock_amount - FEE, &taker_script)],
        0, tx_expiry_height, &taker_script, &taker, None);
    let claim = sign(fund.hash(), 0, output(lock_amount, &p2sh(&redeem_script)),
        vec![output(lock_amount - FEE, &maker_script)], 0, tx_expiry_height,
        &redeem_script, &maker, Some((&redeem_script, &secret)));
    let refund = sign(fund.hash(), 0, output(lock_amount, &p2sh(&redeem_script)),
        vec![output(lock_amount - FEE, &taker_script)], refund_height, tx_expiry_height,
        &redeem_script, &taker, Some((&redeem_script, &[])));
    println!("{}", json!({
        "network": "catecash-mainnet", "genesis_hex": MAINNET_GENESIS,
        "tip_height": tip, "cate_atoms": lock_amount,
        "refund_height": refund_height, "tx_expiry_height": tx_expiry_height,
        "funding_txid": fund.hash().to_string(),
        "funding_hex": hex::encode(fund.zcash_serialize_to_vec().unwrap()),
        "claim_txid": claim.hash().to_string(),
        "claim_hex": hex::encode(claim.zcash_serialize_to_vec().unwrap()),
        "refund_txid": refund.hash().to_string(),
        "refund_hex": hex::encode(refund.zcash_serialize_to_vec().unwrap()),
        "redeem_script_hex": hex::encode(redeem_script),
        "secret_hash_hex": hex::encode(hash),
        "maker_cate_claim_key_hex": hex::encode(maker_pubkey.serialize()),
        "taker_cate_refund_key_hex": hex::encode(taker_pubkey.serialize()),
    }));
}
