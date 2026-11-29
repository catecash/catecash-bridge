//! Isolated Solana escrow checks for a pinned network profile.
//! It does not lock CATE or represent a completed cross-chain swap.
//! The owner-only record is written before any transaction and permits a rerun.

use std::{
    env,
    error::Error,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    str::FromStr,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use borsh::BorshDeserialize;
use catecash_solana_orderbook::{Instruction as OrderInstruction, Order, Status};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use solana_client::rpc_client::RpcClient;
use solana_sdk::{
    clock::Clock,
    commitment_config::CommitmentConfig,
    instruction::{AccountMeta, Instruction},
    program_pack::Pack,
    pubkey::Pubkey,
    signature::{read_keypair_file, Keypair, Signature, Signer},
    system_instruction, system_program, sysvar,
    transaction::Transaction,
};
use spl_token::{instruction as token_instruction, state::Account as TokenAccount};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const RPC: &str = "https://api.devnet.solana.com";
const SOLANA_GENESIS: &str = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";
const MINT: &str = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU";
const CATE_GENESIS: &str = "6b9c4d783359202111571c123309b2c0511d1bf9036f74dee4921f04e1f0a9cf";
const UNITS: u64 = 100_000; // 0.1 test USDC
const TOKEN_2022_ID: Pubkey = solana_sdk::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
static PROFILE: OnceLock<Profile> = OnceLock::new();

struct Profile {
    network: String,
    rpc: String,
    solana_genesis: String,
    mint: String,
    token_program: Pubkey,
    asset_label: String,
    cate_genesis: String,
    program: String,
    units: u64,
    admin: Option<Pubkey>,
}

fn profile() -> &'static Profile {
    PROFILE.get().expect("network profile initialized")
}

fn load_profile(path: Option<&str>) -> Result<Profile> {
    let value = if let Some(path) = path {
        serde_json::from_slice::<Value>(&fs::read(path)?)?
    } else {
        json!({
            "network": "solana-devnet",
            "rpc": RPC,
            "solana_genesis": SOLANA_GENESIS,
            "mint": MINT,
            "cate_genesis": CATE_GENESIS,
            "program": "6Daor44V9m9SgnPG9Hc46rznG1mwFKMFJZMNuH5sZTpX",
            "units": UNITS,
            "funded_tests_enabled": true,
        })
    };
    let network = field(&value, "network")?;
    let rpc = field(&value, "rpc")?;
    let expected_rpc = match network {
        "solana-devnet" => RPC,
        "solana-testnet" => "https://api.testnet.solana.com",
        "solana-mainnet" => "https://api.mainnet-beta.solana.com",
        _ => return Err("unsupported Solana network profile".into()),
    };
    check(
        rpc == expected_rpc,
        "network RPC does not match the named cluster",
    )?;
    check(
        value["funded_tests_enabled"].as_bool() == Some(true),
        "funded tests are disabled in this profile",
    )?;
    let program = field(&value, "program")?;
    Pubkey::from_str(program)?;
    let mint = field(&value, "mint")?;
    Pubkey::from_str(mint)?;
    let token_program = value["token_program"]
        .as_str()
        .map(Pubkey::from_str)
        .transpose()?
        .unwrap_or(spl_token::id());
    check(
        token_program == spl_token::id() || token_program == TOKEN_2022_ID,
        "unsupported token program",
    )?;
    let asset_label = value["asset_label"].as_str().unwrap_or("SPL token");
    if network == "solana-testnet" {
        check(
            asset_label.starts_with("mock USDC"),
            "Solana Testnet requires an explicitly labeled mock token",
        )?;
    }
    let cate_genesis = field(&value, "cate_genesis")?;
    bytes::<32>(cate_genesis)?;
    let units = value["units"].as_u64().ok_or("profile units")?;
    let admin = value["admin_pubkey"]
        .as_str()
        .map(Pubkey::from_str)
        .transpose()?;
    check(
        units > 0 && units <= 100_000,
        "test amount exceeds 100000 base-unit rehearsal limit",
    )?;
    if network == "solana-mainnet" {
        check(
            env::var("CATE_MAINNET_LIVE_TEST_PROGRAM").ok().as_deref() == Some(program),
            "mainnet funded test requires explicit matching program acknowledgement",
        )?;
    }
    Ok(Profile {
        network: network.to_string(),
        rpc: rpc.to_string(),
        solana_genesis: field(&value, "solana_genesis")?.to_string(),
        mint: mint.to_string(),
        token_program,
        asset_label: asset_label.to_string(),
        cate_genesis: cate_genesis.to_string(),
        program: program.to_string(),
        units,
        admin,
    })
}

fn check(ok: bool, reason: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(reason.into())
    }
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value[name]
        .as_str()
        .ok_or_else(|| format!("missing record field: {name}").into())
}

fn bytes<const N: usize>(hex_value: &str) -> Result<[u8; N]> {
    Ok(hex::decode(hex_value)?
        .try_into()
        .map_err(|_| "wrong byte length")?)
}

fn account_exists(rpc: &RpcClient, key: &Pubkey) -> Result<bool> {
    Ok(rpc
        .get_account_with_commitment(key, CommitmentConfig::confirmed())?
        .value
        .is_some())
}

fn clock(rpc: &RpcClient) -> Result<Clock> {
    Ok(bincode::deserialize(
        &rpc.get_account_data(&sysvar::clock::id())?,
    )?)
}

fn token(rpc: &RpcClient, key: &Pubkey) -> Result<TokenAccount> {
    let account = rpc.get_account(key)?;
    check(
        account.owner == profile().token_program,
        "token account program mismatch",
    )?;
    check(
        account.data.len() >= TokenAccount::LEN,
        "token account data is too short",
    )?;
    Ok(TokenAccount::unpack(&account.data[..TokenAccount::LEN])?)
}

fn token_ix(mut instruction: Instruction) -> Instruction {
    instruction.program_id = profile().token_program;
    instruction
}

fn stored_order(rpc: &RpcClient, key: &Pubkey) -> Result<Order> {
    Ok(Order::deserialize(&mut &rpc.get_account_data(key)?[..])?)
}

fn addresses(program: &Pubkey, maker: &Pubkey, id: &[u8; 32]) -> (Pubkey, Pubkey, Pubkey) {
    let (order, _) = Pubkey::find_program_address(&[b"order", maker.as_ref(), id], program);
    let (vault, _) = Pubkey::find_program_address(&[b"vault", order.as_ref()], program);
    let (authority, _) = Pubkey::find_program_address(&[b"authority", order.as_ref()], program);
    (order, vault, authority)
}

fn instruction(program: Pubkey, data: OrderInstruction, accounts: Vec<AccountMeta>) -> Instruction {
    Instruction {
        program_id: program,
        accounts,
        data: borsh::to_vec(&data).expect("instruction"),
    }
}

fn transaction(
    rpc: &RpcClient,
    payer: &Keypair,
    others: &[&Keypair],
    ixs: Vec<Instruction>,
) -> Result<Transaction> {
    let mut signers: Vec<&dyn Signer> = vec![payer];
    signers.extend(others.iter().map(|signer| *signer as &dyn Signer));
    Ok(Transaction::new_signed_with_payer(
        &ixs,
        Some(&payer.pubkey()),
        &signers,
        rpc.get_latest_blockhash()?,
    ))
}

fn send(
    rpc: &RpcClient,
    payer: &Keypair,
    others: &[&Keypair],
    ixs: Vec<Instruction>,
) -> Result<Signature> {
    let signature = rpc.send_and_confirm_transaction(&transaction(rpc, payer, others, ixs)?)?;
    let started = Instant::now();
    loop {
        if rpc
            .confirm_transaction_with_commitment(&signature, CommitmentConfig::finalized())?
            .value
        {
            return Ok(signature);
        }
        check(
            started.elapsed() < Duration::from_secs(90),
            "transaction did not finalize within 90 seconds; rerun with the recovery record",
        )?;
        thread::sleep(Duration::from_secs(1));
    }
}

fn rejected(
    rpc: &RpcClient,
    payer: &Keypair,
    others: &[&Keypair],
    ix: Instruction,
    name: &str,
) -> Result<()> {
    let simulation = rpc.simulate_transaction(&transaction(rpc, payer, others, vec![ix])?)?;
    check(
        simulation.value.err.is_some(),
        &format!("{name} unexpectedly succeeded"),
    )
}

fn post_ix(
    program: Pubkey,
    maker: Pubkey,
    source: Pubkey,
    mint: Pubkey,
    id: [u8; 32],
    secret: [u8; 32],
    expiry: i64,
    refund: i64,
) -> Result<Instruction> {
    let (order, vault, _) = addresses(&program, &maker, &id);
    let mut accounts = vec![
        AccountMeta::new(maker, true),
        AccountMeta::new(order, false),
        AccountMeta::new(vault, false),
        AccountMeta::new(source, false),
        AccountMeta::new_readonly(mint, false),
        AccountMeta::new_readonly(profile().token_program, false),
        AccountMeta::new_readonly(system_program::id(), false),
    ];
    if profile().admin.is_some() {
        accounts.push(AccountMeta::new_readonly(
            asset_address(program, mint),
            false,
        ));
    }
    Ok(instruction(
        program,
        OrderInstruction::Post {
            id,
            cate_genesis: bytes(&profile().cate_genesis)?,
            cate_atoms: if profile().admin.is_some() { profile().units } else { 10_000 },
            usdc_atoms: profile().units,
            maker_cate_claim_key: [2; 33],
            secret_hash: Sha256::digest(secret).into(),
            expiry,
            usdc_refund_time: refund,
        },
        accounts,
    ))
}

fn accept_ix(program: Pubkey, taker: Pubkey, recipient: Pubkey, order: Pubkey) -> Instruction {
    let mut accounts = vec![
        AccountMeta::new_readonly(taker, true),
        AccountMeta::new(order, false),
        AccountMeta::new_readonly(recipient, false),
    ];
    if profile().admin.is_some() {
        accounts.push(AccountMeta::new_readonly(
            asset_address(program, profile().mint.parse().expect("profile mint")),
            false,
        ));
    }
    instruction(
        program,
        OrderInstruction::Accept {
            cate_refund_key: [3; 33],
            cate_refund_height: 1,
        },
        accounts,
    )
}

fn settle_ix(
    program: Pubkey,
    caller: Pubkey,
    maker: Pubkey,
    id: &[u8; 32],
    mint: Pubkey,
    destination: Pubkey,
    data: OrderInstruction,
) -> Instruction {
    let (order, vault, authority) = addresses(&program, &maker, id);
    let mut accounts = vec![
        AccountMeta::new_readonly(caller, true),
        AccountMeta::new(order, false),
        AccountMeta::new(vault, false),
        AccountMeta::new(destination, false),
        AccountMeta::new_readonly(mint, false),
        AccountMeta::new_readonly(authority, false),
        AccountMeta::new_readonly(profile().token_program, false),
        AccountMeta::new(maker, false),
    ];
    if profile().admin.is_some() {
        accounts.push(AccountMeta::new_readonly(
            asset_address(program, mint),
            false,
        ));
    }
    instruction(program, data, accounts)
}

fn asset_address(program: Pubkey, mint: Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"asset", mint.as_ref()], &program).0
}

fn record(
    path: &Path,
    mode: &str,
    maker: &Keypair,
    source: Pubkey,
    program: Pubkey,
    rpc: &RpcClient,
    mint: Pubkey,
    taker_key_file: Option<&str>,
) -> Result<Value> {
    if path.exists() {
        let saved: Value = serde_json::from_slice(&fs::read(path)?)?;
        check(
            field(&saved, "program")? == program.to_string(),
            "record program mismatch",
        )?;
        check(
            field(&saved, "maker")? == maker.pubkey().to_string(),
            "record maker mismatch",
        )?;
        check(
            field(&saved, "source")? == source.to_string(),
            "record source mismatch",
        )?;
        check(
            field(&saved, "mint")? == profile().mint,
            "record mint mismatch",
        )?;
        check(
            saved["token_program"]
                .as_str()
                .unwrap_or("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA")
                == profile().token_program.to_string(),
            "record token program mismatch",
        )?;
        check(
            saved["network"].as_str() == Some(profile().network.as_str()),
            "record network mismatch",
        )?;
        check(
            saved["usdc_units"].as_u64() == Some(profile().units),
            "record amount mismatch",
        )?;
        if profile().admin.is_some() {
            check(saved["cate_atoms"].as_u64() == Some(profile().units),
                "fixed-rate CATE amount missing from recovery record")?;
        }
        check(
            saved["mode"].as_str().unwrap_or("claim") == mode,
            "record mode mismatch",
        )?;
        return Ok(saved);
    }
    let before = token(rpc, &source)?;
    check(
        before.owner == maker.pubkey() && before.mint == mint && before.amount >= profile().units,
        "invalid or insufficient maker token account",
    )?;
    let taker = if let Some(file) = taker_key_file {
        check(Path::new(file).is_absolute(), "taker key path must be absolute")?;
        read_keypair_file(file).map_err(|e| format!("taker keypair: {e}"))?
    } else {
        Keypair::new()
    };
    let recipient = Keypair::new();
    let id: [u8; 32] = Sha256::digest(Keypair::new().to_bytes()).into();
    let secret: [u8; 32] = Sha256::digest(Keypair::new().to_bytes()).into();
    let now = clock(rpc)?.unix_timestamp;
    let expiry = now + if mode == "refund" { 3660 } else { 7200 };
    let refund = expiry + 6 * 60 * 60;
    let saved = json!({
        "network": profile().network.as_str(),
        "purpose": "isolated-test-token-escrow",
        "mode": mode,
        "program": program.to_string(),
        "mint": profile().mint.as_str(),
        "token_program": profile().token_program.to_string(),
        "maker": maker.pubkey().to_string(),
        "source": source.to_string(),
        "source_before": before.amount,
        "taker_key_hex": if taker_key_file.is_none() { Some(hex::encode(taker.to_bytes())) } else { None },
        "taker_key_file": taker_key_file,
        "taker_pubkey": taker.pubkey().to_string(),
        "recipient_key_hex": hex::encode(recipient.to_bytes()),
        "id_hex": hex::encode(id),
        "secret_hex": hex::encode(secret),
        "expiry": expiry,
        "refund": refund,
        "usdc_units": profile().units,
        "cate_atoms": if profile().admin.is_some() { profile().units } else { 10_000 },
    });
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(serde_json::to_string_pretty(&saved)?.as_bytes())?;
    file.sync_all()?;
    Ok(saved)
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    check(
        args.len() == 6 || (args.len() == 8 && args[6] == "--profile"),
        "usage: devnet_roundtrip <claim|refund|cancel> <maker-keypair> <program-id> <maker-usdc-token-account> <owner-only-record> [--profile profile.json]",
    )?;
    PROFILE
        .set(load_profile(if args.len() == 8 {
            Some(&args[7])
        } else {
            None
        })?)
        .map_err(|_| "network profile already initialized")?;
    let mode = args[1].as_str();
    check(
        mode == "claim" || mode == "refund" || mode == "cancel",
        "mode must be claim, refund, or cancel",
    )?;
    let maker = read_keypair_file(&args[2]).map_err(|e| format!("maker keypair: {e}"))?;
    let program = Pubkey::from_str(&args[3])?;
    check(
        program.to_string() == profile().program,
        "profile program mismatch",
    )?;
    let source = Pubkey::from_str(&args[4])?;
    let path = Path::new(&args[5]);
    let fresh_record = !path.exists();
    let mint = Pubkey::from_str(&profile().mint)?;
    let rpc =
        RpcClient::new_with_commitment(profile().rpc.to_string(), CommitmentConfig::confirmed());
    check(
        rpc.get_genesis_hash()?.to_string() == profile().solana_genesis,
        "Solana genesis mismatch",
    )?;
    check(
        rpc.get_account(&program)?.executable,
        "program is not executable on selected cluster",
    )?;
    let saved = record(path, mode, &maker, source, program, &rpc, mint,
        env::var("CATE_TEST_TAKER_KEYPAIR").ok().as_deref())?;
    let taker = if let Some(file) = saved["taker_key_file"].as_str() {
        read_keypair_file(file).map_err(|e| format!("taker keypair: {e}"))?
    } else {
        Keypair::from_bytes(&bytes::<64>(field(&saved, "taker_key_hex")?)?)?
    };
    if let Some(pubkey) = saved["taker_pubkey"].as_str() {
        check(taker.pubkey().to_string() == pubkey, "record taker key mismatch")?;
    }
    let recipient = Keypair::from_bytes(&bytes::<64>(field(&saved, "recipient_key_hex")?)?)?;
    let id = bytes::<32>(field(&saved, "id_hex")?)?;
    let secret = bytes::<32>(field(&saved, "secret_hex")?)?;
    let expiry = saved["expiry"].as_i64().ok_or("record expiry")?;
    let refund = saved["refund"].as_i64().ok_or("record refund")?;
    check(
        saved["source_before"].as_u64().is_some(),
        "record source balance",
    )?;
    let (order_key, vault, _) = addresses(&program, &maker.pubkey(), &id);
    check(maker.pubkey() != taker.pubkey(), "taker must be distinct")?;
    if !account_exists(&rpc, &recipient.pubkey())? {
        let lamports = rpc.get_minimum_balance_for_rent_exemption(TokenAccount::LEN)?;
        let sig = send(
            &rpc,
            &maker,
            &[&recipient],
            vec![
                system_instruction::create_account(
                    &maker.pubkey(),
                    &recipient.pubkey(),
                    lamports,
                    TokenAccount::LEN as u64,
                    &profile().token_program,
                ),
                token_ix(token_instruction::initialize_account3(
                    &spl_token::id(),
                    &recipient.pubkey(),
                    &mint,
                    &taker.pubkey(),
                )?),
            ],
        )?;
        println!("Created taker token account: {sig}");
    }
    let recipient_state = token(&rpc, &recipient.pubkey())?;
    check(
        recipient_state.mint == mint && recipient_state.owner == taker.pubkey(),
        "recipient token account mismatch",
    )?;
    if !account_exists(&rpc, &order_key)? {
        if profile().admin.is_some() {
            let mut wrong_rate = post_ix(program, maker.pubkey(), source, mint,
                [0xa5; 32], secret, expiry, refund)?;
            let mut data = OrderInstruction::try_from_slice(&wrong_rate.data)?;
            if let OrderInstruction::Post { ref mut cate_atoms, .. } = data {
                *cate_atoms += 1;
            }
            wrong_rate.data = borsh::to_vec(&data)?;
            rejected(&rpc, &maker, &[], wrong_rate, "variable-rate swap")?;
            println!("Variable-rate swap rejected by {} simulation", profile().network);
        }
        let sig = send(
            &rpc,
            &maker,
            &[],
            vec![post_ix(
                program,
                maker.pubkey(),
                source,
                mint,
                id,
                secret,
                expiry,
                refund,
            )?],
        )?;
        println!(
            "Posted {} {} base units: {sig}",
            profile().units,
            profile().asset_label
        );
    }
    let mut order = stored_order(&rpc, &order_key)?;
    let mut claim_recipient_before = None;
    let mut refund_source_before = None;
    check(
        order.maker == maker.pubkey()
            && order.id == id
            && order.mint == mint
            && order.usdc_atoms == profile().units
            && order.cate_atoms == if profile().admin.is_some() { profile().units } else { 10_000 },
        "on-chain order identity mismatch",
    )?;
    check(
        order.expiry == expiry
            && order.usdc_refund_time == refund
            && order.secret_hash == Sha256::digest(secret).as_slice(),
        "on-chain deadline or secret mismatch",
    )?;
    if mode == "cancel" {
        if fresh_record {
            check(order.status == Status::Open, "new cancel order is not open")?;
            check(
                token(&rpc, &vault)?.amount == profile().units,
                "new cancel escrow mismatch",
            )?;
            println!("Posted cancel test order {order_key}; restart this client with the same record to cancel it");
            println!("Recovery record: {}", path.display());
            return Ok(());
        }
        if order.status == Status::Open {
            let vault_before = token(&rpc, &vault)?.amount;
            let source_before_cancel = token(&rpc, &source)?.amount;
            rejected(
                &rpc,
                &maker,
                &[&taker],
                accept_ix(program, taker.pubkey(), source, order_key),
                "recipient owned by another wallet",
            )?;
            rejected(
                &rpc,
                &maker,
                &[&taker],
                settle_ix(
                    program,
                    taker.pubkey(),
                    maker.pubkey(),
                    &id,
                    mint,
                    source,
                    OrderInstruction::Cancel,
                ),
                "unauthorized cancellation",
            )?;
            rejected(
                &rpc,
                &maker,
                &[],
                settle_ix(
                    program,
                    maker.pubkey(),
                    maker.pubkey(),
                    &id,
                    mint,
                    recipient.pubkey(),
                    OrderInstruction::Cancel,
                ),
                "diverted cancellation",
            )?;
            rejected(
                &rpc,
                &maker,
                &[],
                settle_ix(
                    program,
                    maker.pubkey(),
                    maker.pubkey(),
                    &id,
                    mint,
                    recipient.pubkey(),
                    OrderInstruction::Claim { secret },
                ),
                "claim before acceptance",
            )?;
            check(
                token(&rpc, &vault)?.amount == vault_before,
                "rejected cancel changed escrow",
            )?;
            let sig = send(
                &rpc,
                &maker,
                &[],
                vec![settle_ix(
                    program,
                    maker.pubkey(),
                    maker.pubkey(),
                    &id,
                    mint,
                    source,
                    OrderInstruction::Cancel,
                )],
            )?;
            println!("Cancelled open order after client restart: {sig}");
            check(
                token(&rpc, &source)?.amount == source_before_cancel + profile().units,
                "maker did not receive exact cancellation amount",
            )?;
            order = stored_order(&rpc, &order_key)?;
        }
        check(
            order.status == Status::Cancelled,
            "order did not reach cancelled status",
        )?;
        check(
            !account_exists(&rpc, &vault)?,
            "cancelled vault should be closed",
        )?;
        rejected(
            &rpc,
            &maker,
            &[],
            post_ix(
                program,
                maker.pubkey(),
                source,
                mint,
                id,
                secret,
                expiry,
                refund,
            )?,
            "reused order ID",
        )?;
        println!(
            "{} cancellation path verified: order={order_key}",
            profile().network
        );
        println!("Recovery record: {}", path.display());
        return Ok(());
    }
    if order.status == Status::Open {
        check(
            token(&rpc, &vault)?.amount == profile().units,
            "posted vault amount mismatch",
        )?;
        rejected(
            &rpc,
            &maker,
            &[&taker],
            accept_ix(program, taker.pubkey(), source, order_key),
            "recipient owned by another wallet",
        )?;
        check(
            token(&rpc, &vault)?.amount == profile().units,
            "rejected accept changed escrow",
        )?;
        println!(
            "Foreign-owned recipient rejected by {} simulation",
            profile().network
        );
        let sig = send(
            &rpc,
            &maker,
            &[&taker],
            vec![accept_ix(
                program,
                taker.pubkey(),
                recipient.pubkey(),
                order_key,
            )],
        )?;
        println!("Accepted by second wallet: {sig}");
        order = stored_order(&rpc, &order_key)?;
    }
    check(
        order.taker == taker.pubkey() && order.taker_usdc_account == recipient.pubkey(),
        "recorded recipient mismatch",
    )?;
    if order.status == Status::Matched {
        check(
            order.expiry == expiry && order.usdc_refund_time == refund,
            "recorded deadlines changed",
        )?;
        let vault_before = token(&rpc, &vault)?.amount;
        let recipient_before = token(&rpc, &recipient.pubkey())?.amount;
        rejected(
            &rpc,
            &maker,
            &[&taker],
            accept_ix(program, taker.pubkey(), recipient.pubkey(), order_key),
            "duplicate acceptance",
        )?;
        rejected(
            &rpc,
            &maker,
            &[],
            settle_ix(
                program,
                maker.pubkey(),
                maker.pubkey(),
                &id,
                mint,
                source,
                OrderInstruction::Cancel,
            ),
            "matched cancellation",
        )?;
        rejected(
            &rpc,
            &maker,
            &[],
            settle_ix(
                program,
                maker.pubkey(),
                maker.pubkey(),
                &id,
                mint,
                recipient.pubkey(),
                OrderInstruction::Claim { secret: [7; 32] },
            ),
            "wrong preimage",
        )?;
        rejected(
            &rpc,
            &maker,
            &[],
            settle_ix(
                program,
                maker.pubkey(),
                maker.pubkey(),
                &id,
                mint,
                source,
                OrderInstruction::Claim { secret },
            ),
            "recipient diversion",
        )?;
        let now = clock(&rpc)?.unix_timestamp;
        if now < refund {
            rejected(
                &rpc,
                &maker,
                &[],
                settle_ix(
                    program,
                    maker.pubkey(),
                    maker.pubkey(),
                    &id,
                    mint,
                    source,
                    OrderInstruction::Refund,
                ),
                "early refund",
            )?;
            println!("Early refund rejected by {} simulation", profile().network);
        }
        check(
            token(&rpc, &vault)?.amount == vault_before
                && token(&rpc, &recipient.pubkey())?.amount == recipient_before,
            "rejected actions changed balances",
        )?;
        println!("Duplicate accept, cancel, wrong secret, and diversion rejected");
        if mode == "claim" {
            claim_recipient_before = Some(token(&rpc, &recipient.pubkey())?.amount);
            let sig = send(
                &rpc,
                &maker,
                &[],
                vec![settle_ix(
                    program,
                    maker.pubkey(),
                    maker.pubkey(),
                    &id,
                    mint,
                    recipient.pubkey(),
                    OrderInstruction::Claim { secret },
                )],
            )?;
            println!(
                "Claimed exact {} {} base units: {sig}",
                profile().units,
                profile().asset_label
            );
            order = stored_order(&rpc, &order_key)?;
        } else if now >= refund {
            refund_source_before = Some(token(&rpc, &source)?.amount);
            let sig = send(
                &rpc,
                &maker,
                &[],
                vec![settle_ix(
                    program,
                    maker.pubkey(),
                    maker.pubkey(),
                    &id,
                    mint,
                    source,
                    OrderInstruction::Refund,
                )],
            )?;
            println!(
                "Refunded exact {} {} base units: {sig}",
                profile().units,
                profile().asset_label
            );
            order = stored_order(&rpc, &order_key)?;
        } else {
            println!("Matched refund order {order_key} is funded and bound; refund available after unix time {refund}");
            println!("Recovery record: {}", path.display());
            return Ok(());
        }
    }
    if mode == "claim" {
        check(
            order.status == Status::Claimed,
            "order did not reach claimed status",
        )?;
        if let Some(previous) = claim_recipient_before {
            check(
                token(&rpc, &recipient.pubkey())?.amount == previous + profile().units,
                "recipient did not receive exact amount",
            )?;
        }
    } else {
        check(
            order.status == Status::Refunded,
            "order did not reach refunded status",
        )?;
        if let Some(previous) = refund_source_before {
            check(
                token(&rpc, &source)?.amount == previous + profile().units,
                "maker did not receive exact refund",
            )?;
        }
    }
    check(
        !account_exists(&rpc, &vault)?,
        "escrow vault should be closed",
    )?;
    println!("{} {mode} path verified: order={order_key}, recipient={}, expiry={expiry}, refund={refund}", profile().network, recipient.pubkey());
    println!("Recovery record: {}", path.display());
    Ok(())
}
