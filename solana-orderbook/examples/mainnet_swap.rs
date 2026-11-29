//! One controlled 1 CATE / 100 Catecoin Mainnet swap. The owner-only record is
//! prepared before posting and binds both chains. Each phase is restartable.
use std::{env, error::Error, fs, os::unix::fs::PermissionsExt, path::Path, str::FromStr,
    thread, time::{Duration, Instant}};

use borsh::BorshDeserialize;
use catecash_solana_orderbook::{Asset, AssetKind, Instruction as SwapIx, Order, Status};
use serde_json::Value;
use sha2::{Digest, Sha256};
use solana_client::rpc_client::RpcClient;
use solana_sdk::{
    bpf_loader_upgradeable,
    clock::Clock,
    commitment_config::CommitmentConfig,
    instruction::{AccountMeta, Instruction},
    program_pack::Pack,
    pubkey::Pubkey,
    signature::{read_keypair_file, Keypair, Signature, Signer},
    system_program, sysvar,
    transaction::Transaction,
};
use spl_token::state::Account as TokenAccount;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const RPC: &str = "https://api.mainnet-beta.solana.com";
const GENESIS: &str = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";
const PROGRAM: &str = "6AgT9VcmLgLESMxqAGXyt82U8FMf68YmgBLSf5azsbZH";
const PROGRAM_HASH: &str = "15c7744ca6cdd2ebb88148109d98aa7d7af4ec327f911a4b216fcd1e2b9e8479";
const MINT: &str = "4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump";
const TOKEN_2022: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";
const MAKER: &str = "2UxeCco8B2DxhQDYEG3EG3b38MVZ4RYZNv4HMSjr2oEA";
const TAKER: &str = "GJTGQEwH1Xnk3c8dFScoSYSi2QAzApo5ia1zHiTFPZWt";
const SOURCE: &str = "9Ggqo2RaKnLUcDbTGhdzXgGFKbNK4HeK6bYhVKVkS823";
const RECIPIENT: &str = "CTnMyTxVnhkB7FvQzW7wZu3Trm7dqEyXwKwgRP4C8CbD";
const CATE_GENESIS: &str = "050bf7476db81684aeb38337fc931bd8bc4480fde43fb0a14fef172f85c5c323";
const AMOUNT: u64 = 100_000_000;

fn check(ok: bool, reason: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(reason.into()) }
}
fn str_field<'a>(record: &'a Value, name: &str) -> Result<&'a str> {
    record[name].as_str().ok_or_else(|| format!("missing {name}").into())
}
fn bytes<const N: usize>(value: &str) -> Result<[u8; N]> {
    Ok(hex::decode(value)?.try_into().map_err(|_| "wrong byte length")?)
}
fn key(value: &str) -> Result<Pubkey> { Ok(Pubkey::from_str(value)?) }

fn verify_program(rpc: &RpcClient, program: Pubkey) -> Result<()> {
    check(rpc.get_genesis_hash()?.to_string() == GENESIS, "Solana genesis mismatch")?;
    let account = rpc.get_account(&program)?;
    check(account.executable && account.owner == bpf_loader_upgradeable::id()
        && account.data.len() == 36 && account.data[..4] == 2u32.to_le_bytes(),
        "program loader mismatch")?;
    let data_address = Pubkey::new_from_array(account.data[4..36].try_into()?);
    let data = rpc.get_account(&data_address)?;
    check(data.owner == bpf_loader_upgradeable::id() && data.data.len() >= 45
        && data.data[..4] == 3u32.to_le_bytes() && data.data[12] == 1,
        "ProgramData loader mismatch")?;
    check(Pubkey::new_from_array(data.data[13..45].try_into()?) == key(MAKER)?,
        "upgrade authority changed")?;
    check(hex::encode(Sha256::digest(&data.data[45..])) == PROGRAM_HASH,
        "program bytecode changed")?;
    Ok(())
}
fn token(rpc: &RpcClient, address: Pubkey, owner: Pubkey, mint: Pubkey) -> Result<u64> {
    let account = rpc.get_account(&address)?;
    check(account.owner == key(TOKEN_2022)? && account.data.len() >= TokenAccount::LEN,
        "token account program or length mismatch")?;
    let state = TokenAccount::unpack(&account.data[..TokenAccount::LEN])?;
    check(state.owner == owner && state.mint == mint, "token account owner or mint mismatch")?;
    Ok(state.amount)
}
fn order_address(program: Pubkey, maker: Pubkey, id: &[u8; 32]) -> (Pubkey, Pubkey, Pubkey) {
    let order = Pubkey::find_program_address(&[b"order", maker.as_ref(), id], &program).0;
    let vault = Pubkey::find_program_address(&[b"vault", order.as_ref()], &program).0;
    let authority = Pubkey::find_program_address(&[b"authority", order.as_ref()], &program).0;
    (order, vault, authority)
}
fn asset_address(program: Pubkey, mint: Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"asset", mint.as_ref()], &program).0
}
fn read_order(rpc: &RpcClient, address: Pubkey) -> Result<Option<Order>> {
    Ok(rpc.get_account_with_commitment(&address, CommitmentConfig::finalized())?.value
        .map(|account| Order::try_from_slice(&account.data)).transpose()?)
}
fn ix(program: Pubkey, data: SwapIx, accounts: Vec<AccountMeta>) -> Result<Instruction> {
    Ok(Instruction { program_id: program, accounts, data: borsh::to_vec(&data)? })
}
fn submit(rpc: &RpcClient, signer: &Keypair, instruction: Instruction) -> Result<Signature> {
    let tx = Transaction::new_signed_with_payer(
        &[instruction], Some(&signer.pubkey()), &[signer], rpc.get_latest_blockhash()?);
    let signature = rpc.send_and_confirm_transaction(&tx)?;
    let started = Instant::now();
    loop {
        if rpc.confirm_transaction_with_commitment(&signature, CommitmentConfig::finalized())?.value {
            return Ok(signature);
        }
        check(started.elapsed() < Duration::from_secs(90),
            "transaction finalization timed out; recheck the order before retrying")?;
        thread::sleep(Duration::from_secs(1));
    }
}
fn clock(rpc: &RpcClient) -> Result<Clock> {
    Ok(bincode::deserialize(&rpc.get_account_data(&sysvar::clock::id())?)?)
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    check(args.len() == 5 && ["state", "post", "accept", "claim", "cancel", "refund"].contains(&args[1].as_str()),
        "usage: mainnet_swap <state|post|accept|claim|cancel|refund> <owner-only-record> <maker-key> <taker-key>")?;
    let record_path = Path::new(&args[2]);
    check(record_path.is_absolute() && fs::metadata(record_path)?.permissions().mode() & 0o077 == 0,
        "record must be an owner-only absolute path")?;
    let record: Value = serde_json::from_slice(&fs::read(record_path)?)?;
    check(str_field(&record, "network")? == "catecash-mainnet"
        && str_field(&record, "cate_genesis_hex")? == CATE_GENESIS
        && str_field(&record, "solana_program")? == PROGRAM
        && str_field(&record, "mint")? == MINT
        && record["cate_atoms"].as_u64() == Some(AMOUNT)
        && record["token_atoms"].as_u64() == Some(AMOUNT), "record chain or amount mismatch")?;
    for name in ["cate_funding_hex", "cate_claim_hex", "cate_refund_hex"] {
        check(str_field(&record, name)?.len() > 200, "CATE signed recovery path missing")?;
    }
    let maker = read_keypair_file(&args[3]).map_err(|e| format!("maker key: {e}"))?;
    let taker = read_keypair_file(&args[4]).map_err(|e| format!("taker key: {e}"))?;
    check(maker.pubkey() == key(MAKER)? && taker.pubkey() == key(TAKER)?,
        "Solana signer identity mismatch")?;
    let program = key(PROGRAM)?;
    let mint = key(MINT)?;
    let source = key(SOURCE)?;
    let recipient = key(RECIPIENT)?;
    let id = bytes::<32>(str_field(&record, "order_id_hex")?)?;
    let secret = bytes::<32>(str_field(&record, "swap_secret_hex")?)?;
    let secret_hash: [u8; 32] = Sha256::digest(secret).into();
    check(hex::encode(secret_hash) == str_field(&record, "secret_hash_hex")?, "secret hash mismatch")?;
    let claim_key = bytes::<33>(str_field(&record, "maker_cate_claim_key_hex")?)?;
    let refund_key = bytes::<33>(str_field(&record, "taker_cate_refund_key_hex")?)?;
    let refund_height = record["cate_refund_height"].as_u64().ok_or("CATE refund height")? as u32;
    let expiry = record["solana_expiry"].as_i64().ok_or("Solana expiry")?;
    let deadline = record["solana_refund_time"].as_i64().ok_or("Solana refund")?;
    let (order_address, vault, authority) = order_address(program, maker.pubkey(), &id);
    let asset_address = asset_address(program, mint);
    let rpc = RpcClient::new_with_commitment(RPC.to_string(), CommitmentConfig::finalized());
    verify_program(&rpc, program)?;
    let maker_amount = token(&rpc, source, maker.pubkey(), mint)?;
    let recipient_amount = token(&rpc, recipient, taker.pubkey(), mint)?;
    let current = read_order(&rpc, order_address)?;
    if let Some(ref order) = current {
        check(order.maker == maker.pubkey() && order.id == id && order.mint == mint
            && order.cate_genesis == bytes::<32>(CATE_GENESIS)?
            && order.cate_atoms == AMOUNT && order.usdc_atoms == AMOUNT
            && order.maker_cate_claim_key == claim_key && order.secret_hash == secret_hash
            && order.expiry == expiry && order.usdc_refund_time == deadline,
            "onchain order terms mismatch")?;
        if order.status != Status::Open {
            check(order.taker == taker.pubkey() && order.taker_usdc_account == recipient
                && order.cate_refund_key == refund_key && order.cate_refund_height == refund_height,
                "onchain acceptance terms mismatch")?;
        }
    }
    if args[1] == "state" {
        println!("order={order_address} status={:?} maker_token={} recipient_token={} deadline={deadline}",
            current.as_ref().map(|o| o.status), maker_amount, recipient_amount);
        return Ok(());
    }
    let asset = Asset::try_from_slice(&rpc.get_account_data(&asset_address)?)?;
    check(asset.mint == mint && asset.token_program == key(TOKEN_2022)? && asset.kind == AssetKind::Fungible,
        "registered asset mismatch")?;
    let clock = clock(&rpc)?;
    match args[1].as_str() {
        "post" => {
            if current.is_some() { println!("order already exists: {order_address}"); return Ok(()); }
            check(asset.enabled && maker_amount >= AMOUNT,
                "asset disabled or maker balance insufficient")?;
            check(expiry >= clock.unix_timestamp + 2 * 60 * 60
                && deadline >= expiry + 6 * 60 * 60 + 15 * 60,
                "insufficient Solana deadline margin")?;
            let instruction = ix(program, SwapIx::Post { id,
                cate_genesis: bytes::<32>(CATE_GENESIS)?, cate_atoms: AMOUNT, usdc_atoms: AMOUNT,
                maker_cate_claim_key: claim_key, secret_hash, expiry, usdc_refund_time: deadline },
                vec![AccountMeta::new(maker.pubkey(), true), AccountMeta::new(order_address, false),
                    AccountMeta::new(vault, false), AccountMeta::new(source, false),
                    AccountMeta::new_readonly(mint, false), AccountMeta::new_readonly(key(TOKEN_2022)?, false),
                    AccountMeta::new_readonly(system_program::id(), false), AccountMeta::new_readonly(asset_address, false)])?;
            println!("post finalized: {} order={order_address}", submit(&rpc, &maker, instruction)?);
        }
        "accept" => {
            let order = current.ok_or("order is not posted")?;
            if order.status == Status::Matched { println!("order already accepted: {order_address}"); return Ok(()); }
            check(order.status == Status::Open && asset.enabled && clock.unix_timestamp + 60 * 60 <= expiry,
                "order unavailable or acceptance window closed")?;
            check(token(&rpc, vault, authority, mint)? == AMOUNT, "vault balance mismatch")?;
            let instruction = ix(program, SwapIx::Accept { cate_refund_key: refund_key,
                cate_refund_height: refund_height },
                vec![AccountMeta::new_readonly(taker.pubkey(), true), AccountMeta::new(order_address, false),
                    AccountMeta::new_readonly(recipient, false), AccountMeta::new_readonly(asset_address, false)])?;
            println!("accept finalized: {} order={order_address}", submit(&rpc, &taker, instruction)?);
        }
        "claim" => {
            let order = current.ok_or("order is not posted")?;
            if order.status == Status::Claimed { println!("order already claimed: {order_address}"); return Ok(()); }
            check(order.status == Status::Matched && record["cate_claim_confirmed"] == true,
                "confirmed CATE maker claim required before Solana claim")?;
            check(token(&rpc, vault, authority, mint)? == AMOUNT, "vault balance mismatch")?;
            let instruction = ix(program, SwapIx::Claim { secret },
                vec![AccountMeta::new_readonly(taker.pubkey(), true), AccountMeta::new(order_address, false),
                    AccountMeta::new(vault, false), AccountMeta::new(recipient, false),
                    AccountMeta::new_readonly(mint, false), AccountMeta::new_readonly(authority, false),
                    AccountMeta::new_readonly(key(TOKEN_2022)?, false), AccountMeta::new(maker.pubkey(), false),
                    AccountMeta::new_readonly(asset_address, false)])?;
            println!("claim finalized: {} order={order_address}", submit(&rpc, &taker, instruction)?);
        }
        "cancel" | "refund" => {
            let order = current.ok_or("order is not posted")?;
            let is_cancel = args[1] == "cancel";
            if order.status == if is_cancel { Status::Cancelled } else { Status::Refunded } {
                println!("order already settled: {order_address}"); return Ok(());
            }
            check(if is_cancel { order.status == Status::Open }
                else { order.status == Status::Matched && clock.unix_timestamp >= deadline },
                "order cannot be recovered in this phase")?;
            let instruction = ix(program, if is_cancel { SwapIx::Cancel } else { SwapIx::Refund },
                vec![AccountMeta::new_readonly(maker.pubkey(), true), AccountMeta::new(order_address, false),
                    AccountMeta::new(vault, false), AccountMeta::new(source, false),
                    AccountMeta::new_readonly(mint, false), AccountMeta::new_readonly(authority, false),
                    AccountMeta::new_readonly(key(TOKEN_2022)?, false), AccountMeta::new(maker.pubkey(), false),
                    AccountMeta::new_readonly(asset_address, false)])?;
            println!("{} finalized: {} order={order_address}", args[1], submit(&rpc, &maker, instruction)?);
        }
        _ => unreachable!(),
    }
    Ok(())
}
