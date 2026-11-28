//! Isolated CATE devnet ↔ local Solana validator rehearsal with mock USDC.
//! Never run this with a public Solana program or live USDC mint.

use std::{
    env,
    error::Error,
    io::Write,
    path::Path,
    process::{Command, Stdio},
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
    native_token::LAMPORTS_PER_SOL,
    program_pack::Pack,
    pubkey::Pubkey,
    signature::{read_keypair_file, Keypair, Signer},
    system_instruction, system_program, sysvar,
    transaction::Transaction,
};
use spl_token::{
    instruction as token_instruction,
    state::{Account as TokenAccount, Mint},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const CATE_ATOMS: u64 = 1_000_000;
const MOCK_USDC_UNITS: u64 = 1_000_000;

fn check(ok: bool, reason: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(reason.into())
    }
}

fn pubkey32(value: &str) -> Result<[u8; 32]> {
    Ok(hex::decode(value)?
        .try_into()
        .map_err(|_| "expected 32 bytes")?)
}

fn pubkey33(value: &str) -> Result<[u8; 33]> {
    Ok(hex::decode(value)?
        .try_into()
        .map_err(|_| "expected 33 bytes")?)
}

fn cate(
    script: &Path,
    phase: &str,
    cookie: &Path,
    key: &Path,
    record: &Path,
    input: Option<&Value>,
) -> Result<Value> {
    let mut command = Command::new("python3");
    command
        .arg(script)
        .arg(phase)
        .arg("--cookie-file")
        .arg(cookie)
        .arg("--record")
        .arg(record)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if phase == "identity" || phase == "prepare" {
        command.arg("--key-file").arg(key);
        command
            .arg("--maker-key-file")
            .arg(env::var("CATE_MAKER_KEY_FILE")?);
    }
    if input.is_some() {
        command.arg("--terms-stdin").stdin(Stdio::piped());
    }
    let mut child = command.spawn()?;
    if let Some(input) = input {
        child
            .stdin
            .take()
            .ok_or("missing CATE helper stdin")?
            .write_all(serde_json::to_string(input)?.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(format!(
            "CATE {phase} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    if matches!(phase, "identity" | "state" | "verify" | "secret") {
        Ok(serde_json::from_slice(&output.stdout)?)
    } else {
        Ok(Value::Null)
    }
}

fn mine_one(miner_dir: &Path, cookie: &Path) -> Result<()> {
    let output = Command::new("python3")
        .arg(miner_dir.join("solo.py"))
        .args(["--rpc-url", "http://127.0.0.1:34342", "--cookie-file"])
        .arg(cookie)
        .args(["--network", "catecash-devnet", "--max-blocks", "1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;
    check(
        output.status.success(),
        &format!(
            "local CATE mining failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    )
}

fn send(
    rpc: &RpcClient,
    payer: &Keypair,
    others: &[&Keypair],
    instructions: Vec<Instruction>,
) -> Result<()> {
    let mut signers: Vec<&dyn Signer> = vec![payer];
    signers.extend(others.iter().map(|signer| *signer as &dyn Signer));
    let tx = Transaction::new_signed_with_payer(
        &instructions,
        Some(&payer.pubkey()),
        &signers,
        rpc.get_latest_blockhash()?,
    );
    rpc.send_and_confirm_transaction(&tx)?;
    Ok(())
}

fn ix(program: Pubkey, data: OrderInstruction, accounts: Vec<AccountMeta>) -> Instruction {
    Instruction {
        program_id: program,
        accounts,
        data: borsh::to_vec(&data).expect("order instruction"),
    }
}

fn addresses(program: Pubkey, maker: Pubkey, id: &[u8; 32]) -> (Pubkey, Pubkey, Pubkey) {
    let (order, _) = Pubkey::find_program_address(&[b"order", maker.as_ref(), id], &program);
    let (vault, _) = Pubkey::find_program_address(&[b"vault", order.as_ref()], &program);
    let (authority, _) = Pubkey::find_program_address(&[b"authority", order.as_ref()], &program);
    (order, vault, authority)
}

fn clock(rpc: &RpcClient) -> Result<Clock> {
    Ok(bincode::deserialize(
        &rpc.get_account_data(&sysvar::clock::id())?,
    )?)
}
fn balance(rpc: &RpcClient, account: Pubkey) -> Result<u64> {
    Ok(TokenAccount::unpack(&rpc.get_account_data(&account)?)?.amount)
}
fn order(rpc: &RpcClient, address: Pubkey) -> Result<Order> {
    let data = rpc.get_account_data(&address)?;
    Ok(Order::deserialize(&mut &data[..])?)
}

fn post(
    program: Pubkey,
    maker: Pubkey,
    source: Pubkey,
    mint: Pubkey,
    id: [u8; 32],
    genesis: [u8; 32],
    cate_key: [u8; 33],
    secret: [u8; 32],
    expiry: i64,
    deadline: i64,
) -> Instruction {
    let (order, vault, _) = addresses(program, maker, &id);
    ix(
        program,
        OrderInstruction::Post {
            id,
            cate_genesis: genesis,
            cate_atoms: CATE_ATOMS,
            usdc_atoms: MOCK_USDC_UNITS,
            maker_cate_claim_key: cate_key,
            secret_hash: Sha256::digest(secret).into(),
            expiry,
            usdc_refund_time: deadline,
        },
        vec![
            AccountMeta::new(maker, true),
            AccountMeta::new(order, false),
            AccountMeta::new(vault, false),
            AccountMeta::new(source, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(spl_token::id(), false),
            AccountMeta::new_readonly(system_program::id(), false),
        ],
    )
}

fn accept(
    program: Pubkey,
    taker: Pubkey,
    recipient: Pubkey,
    order: Pubkey,
    refund_key: [u8; 33],
    refund_height: u32,
) -> Instruction {
    ix(
        program,
        OrderInstruction::Accept {
            cate_refund_key: refund_key,
            cate_refund_height: refund_height,
        },
        vec![
            AccountMeta::new_readonly(taker, true),
            AccountMeta::new(order, false),
            AccountMeta::new_readonly(recipient, false),
        ],
    )
}

fn settle(
    program: Pubkey,
    maker: Pubkey,
    id: &[u8; 32],
    mint: Pubkey,
    destination: Pubkey,
    data: OrderInstruction,
) -> Instruction {
    let (order, vault, authority) = addresses(program, maker, id);
    ix(
        program,
        data,
        vec![
            AccountMeta::new_readonly(maker, true),
            AccountMeta::new(order, false),
            AccountMeta::new(vault, false),
            AccountMeta::new(destination, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(authority, false),
            AccountMeta::new_readonly(spl_token::id(), false),
            AccountMeta::new(maker, false),
        ],
    )
}

fn create_token_account(
    rpc: &RpcClient,
    payer: &Keypair,
    mint: Pubkey,
    owner: Pubkey,
) -> Result<Keypair> {
    let account = Keypair::new();
    send(
        rpc,
        payer,
        &[&account],
        vec![
            system_instruction::create_account(
                &payer.pubkey(),
                &account.pubkey(),
                rpc.get_minimum_balance_for_rent_exemption(TokenAccount::LEN)?,
                TokenAccount::LEN as u64,
                &spl_token::id(),
            ),
            token_instruction::initialize_account3(
                &spl_token::id(),
                &account.pubkey(),
                &mint,
                &owner,
            )?,
        ],
    )?;
    Ok(account)
}

fn cate_count(state: &Value, path: &str, field: &str) -> u64 {
    state["swaps"]
        .as_array()
        .expect("CATE state swaps")
        .iter()
        .find(|swap| swap["path"] == path)
        .and_then(|swap| swap[field].as_u64())
        .expect("CATE state count")
}

fn mine_until(
    script: &Path,
    cookie: &Path,
    key: &Path,
    record: &Path,
    miner: &Path,
    path: &str,
    field: &str,
    target: u64,
    max_blocks: usize,
) -> Result<Value> {
    for _ in 0..max_blocks {
        let state = cate(script, "state", cookie, key, record, None)?;
        if cate_count(&state, path, field) >= target {
            return Ok(state);
        }
        mine_one(miner, cookie)?;
    }
    let state = cate(script, "state", cookie, key, record, None)?;
    check(
        cate_count(&state, path, field) >= target,
        "CATE confirmation did not arrive within local mining limit",
    )?;
    Ok(state)
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    check(args.len() == 9, "usage: cross_chain <loopback-solana-rpc> <mint-keypair> <program-id> <cate-helper> <cate-cookie> <cate-key> <cate-record> <miner-dir>")?;
    check(
        args[1].starts_with("http://127.0.0.1:"),
        "Solana RPC must be loopback",
    )?;
    let rpc = RpcClient::new_with_commitment(args[1].clone(), CommitmentConfig::confirmed());
    let mint = read_keypair_file(&args[2]).map_err(|e| format!("mint keypair: {e}"))?;
    let program: Pubkey = args[3].parse()?;
    let cate_helper = Path::new(&args[4]);
    let cate_cookie = Path::new(&args[5]);
    let cate_key = Path::new(&args[6]);
    let cate_record = Path::new(&args[7]);
    let miner = Path::new(&args[8]);
    check(
        rpc.get_account(&program)?.executable,
        "local Solana program not executable",
    )?;
    check(
        !cate_record.exists(),
        "CATE recovery record already exists; choose a new record",
    )?;

    let identity = cate(
        cate_helper,
        "identity",
        cate_cookie,
        cate_key,
        cate_record,
        None,
    )?;
    check(
        identity["network"] == "catecash-devnet",
        "wrong CATE network",
    )?;
    let genesis = pubkey32(identity["genesis_hex"].as_str().ok_or("CATE genesis")?)?;
    let maker_cate_key = pubkey33(
        identity["maker_cate_claim_key_hex"]
            .as_str()
            .ok_or("maker CATE key")?,
    )?;
    let taker_cate_key = pubkey33(
        identity["taker_cate_refund_key_hex"]
            .as_str()
            .ok_or("taker CATE key")?,
    )?;
    let refund_height = identity["tip_height"].as_u64().ok_or("CATE tip")? as u32 + 6;
    println!("CATE devnet identity verified; refund height {refund_height}");

    let payer = Keypair::new();
    let taker = Keypair::new();
    rpc.request_airdrop(&payer.pubkey(), 20 * LAMPORTS_PER_SOL)?;
    let started = Instant::now();
    while rpc.get_balance(&payer.pubkey())? < 20 * LAMPORTS_PER_SOL {
        check(
            started.elapsed() < Duration::from_secs(30),
            "Solana local airdrop timed out",
        )?;
        thread::sleep(Duration::from_millis(300));
    }
    send(
        &rpc,
        &payer,
        &[&mint],
        vec![
            system_instruction::create_account(
                &payer.pubkey(),
                &mint.pubkey(),
                rpc.get_minimum_balance_for_rent_exemption(Mint::LEN)?,
                Mint::LEN as u64,
                &spl_token::id(),
            ),
            token_instruction::initialize_mint2(
                &spl_token::id(),
                &mint.pubkey(),
                &payer.pubkey(),
                None,
                6,
            )?,
        ],
    )?;
    let source = create_token_account(&rpc, &payer, mint.pubkey(), payer.pubkey())?;
    let recipient = create_token_account(&rpc, &payer, mint.pubkey(), taker.pubkey())?;
    send(
        &rpc,
        &payer,
        &[],
        vec![token_instruction::mint_to(
            &spl_token::id(),
            &mint.pubkey(),
            &source.pubkey(),
            &payer.pubkey(),
            &[],
            2 * MOCK_USDC_UNITS,
        )?],
    )?;
    check(
        balance(&rpc, source.pubkey())? == 2 * MOCK_USDC_UNITS,
        "mock funding balance",
    )?;

    let claim_id: [u8; 32] = Sha256::digest(Keypair::new().to_bytes()).into();
    let refund_id: [u8; 32] = Sha256::digest(Keypair::new().to_bytes()).into();
    let claim_secret: [u8; 32] = Sha256::digest(Keypair::new().to_bytes()).into();
    let refund_secret: [u8; 32] = Sha256::digest(Keypair::new().to_bytes()).into();
    check(
        claim_id != refund_id && claim_secret != refund_secret,
        "duplicate random order material",
    )?;
    let now = clock(&rpc)?.unix_timestamp;
    let claim_deadline = now + 1800;
    let refund_deadline = now + 120;
    send(
        &rpc,
        &payer,
        &[],
        vec![post(
            program,
            payer.pubkey(),
            source.pubkey(),
            mint.pubkey(),
            claim_id,
            genesis,
            maker_cate_key,
            claim_secret,
            now + 900,
            claim_deadline,
        )],
    )?;
    send(
        &rpc,
        &payer,
        &[],
        vec![post(
            program,
            payer.pubkey(),
            source.pubkey(),
            mint.pubkey(),
            refund_id,
            genesis,
            maker_cate_key,
            refund_secret,
            now + 90,
            refund_deadline,
        )],
    )?;
    let (claim_order, claim_vault, _) = addresses(program, payer.pubkey(), &claim_id);
    let (refund_order, refund_vault, _) = addresses(program, payer.pubkey(), &refund_id);
    check(
        balance(&rpc, source.pubkey())? == 0
            && balance(&rpc, claim_vault)? == MOCK_USDC_UNITS
            && balance(&rpc, refund_vault)? == MOCK_USDC_UNITS,
        "Solana orders not fully funded",
    )?;
    send(
        &rpc,
        &payer,
        &[&taker],
        vec![accept(
            program,
            taker.pubkey(),
            recipient.pubkey(),
            claim_order,
            taker_cate_key,
            refund_height,
        )],
    )?;
    send(
        &rpc,
        &payer,
        &[&taker],
        vec![accept(
            program,
            taker.pubkey(),
            recipient.pubkey(),
            refund_order,
            taker_cate_key,
            refund_height,
        )],
    )?;
    for (address, id, secret, deadline) in [
        (claim_order, claim_id, claim_secret, claim_deadline),
        (refund_order, refund_id, refund_secret, refund_deadline),
    ] {
        let state = order(&rpc, address)?;
        check(
            state.status == Status::Matched
                && state.maker == payer.pubkey()
                && state.mint == mint.pubkey()
                && state.cate_genesis == genesis
                && state.cate_atoms == CATE_ATOMS
                && state.usdc_atoms == MOCK_USDC_UNITS
                && state.id == id
                && state.usdc_refund_time == deadline
                && state.maker_cate_claim_key == maker_cate_key
                && state.cate_refund_key == taker_cate_key
                && state.cate_refund_height == refund_height
                && state.taker == taker.pubkey()
                && state.taker_usdc_account == recipient.pubkey()
                && state.secret_hash == Sha256::digest(secret).as_slice(),
            "Solana accepted fill mismatch",
        )?;
    }
    println!("Two exact funded Solana fills verified before CATE locking");

    let terms = json!({
        "network": "catecash-devnet", "cate_genesis_hex": hex::encode(genesis),
        "solana_binding": {"program_id": program.to_string(), "mint": mint.pubkey().to_string(),
            "claim_order": claim_order.to_string(), "refund_order": refund_order.to_string(),
            "usdc_recipient": recipient.pubkey().to_string(), "claim_deadline": claim_deadline,
            "refund_deadline": refund_deadline},
        "swaps": [
            {"path":"claim", "secret_hex":hex::encode(claim_secret), "secret_hash_hex":hex::encode(Sha256::digest(claim_secret)),
             "refund_height":refund_height, "maker_cate_claim_key_hex":hex::encode(maker_cate_key),
             "taker_cate_refund_key_hex":hex::encode(taker_cate_key), "cate_atoms":CATE_ATOMS},
            {"path":"refund", "secret_hex":hex::encode(refund_secret), "secret_hash_hex":hex::encode(Sha256::digest(refund_secret)),
             "refund_height":refund_height, "maker_cate_claim_key_hex":hex::encode(maker_cate_key),
             "taker_cate_refund_key_hex":hex::encode(taker_cate_key), "cate_atoms":CATE_ATOMS}
        ]
    });
    cate(
        cate_helper,
        "prepare",
        cate_cookie,
        cate_key,
        cate_record,
        Some(&terms),
    )?;
    println!(
        "CATE signed transactions saved before broadcast: {}",
        cate_record.display()
    );
    cate(
        cate_helper,
        "fund",
        cate_cookie,
        cate_key,
        cate_record,
        None,
    )?;
    mine_until(
        cate_helper,
        cate_cookie,
        cate_key,
        cate_record,
        miner,
        "claim",
        "funding_confirmations",
        1,
        5,
    )?;
    mine_until(
        cate_helper,
        cate_cookie,
        cate_key,
        cate_record,
        miner,
        "refund",
        "funding_confirmations",
        1,
        5,
    )?;
    check(
        cate(
            cate_helper,
            "verify",
            cate_cookie,
            cate_key,
            cate_record,
            None,
        )?["verified"]
            == true,
        "CATE lock script verification",
    )?;
    println!("Both CATE locks confirmed; scripts and atom amounts match accepted Solana fills");

    cate(
        cate_helper,
        "settle",
        cate_cookie,
        cate_key,
        cate_record,
        None,
    )?;
    mine_until(
        cate_helper,
        cate_cookie,
        cate_key,
        cate_record,
        miner,
        "claim",
        "spend_confirmations",
        1,
        5,
    )?;
    let observed = cate(
        cate_helper,
        "secret",
        cate_cookie,
        cate_key,
        cate_record,
        None,
    )?;
    let observed_secret = pubkey32(
        observed["secret_hex"]
            .as_str()
            .ok_or("revealed CATE secret")?,
    )?;
    check(
        Sha256::digest(observed_secret).as_slice() == order(&rpc, claim_order)?.secret_hash,
        "CATE secret does not match Solana fill",
    )?;
    send(
        &rpc,
        &payer,
        &[],
        vec![settle(
            program,
            payer.pubkey(),
            &claim_id,
            mint.pubkey(),
            recipient.pubkey(),
            OrderInstruction::Claim {
                secret: observed_secret,
            },
        )],
    )?;
    check(
        order(&rpc, claim_order)?.status == Status::Claimed
            && balance(&rpc, recipient.pubkey())? == MOCK_USDC_UNITS,
        "Solana USDC claim mismatch",
    )?;
    println!("CATE maker claim revealed preimage on-chain; Solana paid exact mock USDC to taker");

    let mut cate_state = cate(
        cate_helper,
        "state",
        cate_cookie,
        cate_key,
        cate_record,
        None,
    )?;
    for _ in 0..12 {
        if cate_state["height"].as_u64().unwrap_or(0) >= refund_height as u64 {
            break;
        }
        mine_one(miner, cate_cookie)?;
        cate_state = cate(
            cate_helper,
            "state",
            cate_cookie,
            cate_key,
            cate_record,
            None,
        )?;
    }
    check(
        cate_state["height"].as_u64().unwrap_or(0) >= refund_height as u64,
        "CATE refund height not reached",
    )?;
    cate(
        cate_helper,
        "settle",
        cate_cookie,
        cate_key,
        cate_record,
        None,
    )?;
    mine_until(
        cate_helper,
        cate_cookie,
        cate_key,
        cate_record,
        miner,
        "refund",
        "spend_confirmations",
        1,
        5,
    )?;
    println!("CATE taker refund confirmed before Solana maker refund");

    let waited = Instant::now();
    while clock(&rpc)?.unix_timestamp < refund_deadline {
        check(
            waited.elapsed() < Duration::from_secs(150),
            "Solana local refund deadline not reached",
        )?;
        thread::sleep(Duration::from_secs(1));
    }
    send(
        &rpc,
        &payer,
        &[],
        vec![settle(
            program,
            payer.pubkey(),
            &refund_id,
            mint.pubkey(),
            source.pubkey(),
            OrderInstruction::Refund,
        )],
    )?;
    check(
        order(&rpc, refund_order)?.status == Status::Refunded
            && balance(&rpc, source.pubkey())? == MOCK_USDC_UNITS
            && balance(&rpc, recipient.pubkey())? == MOCK_USDC_UNITS,
        "final Solana balances or refund state mismatch",
    )?;
    let final_cate = cate(
        cate_helper,
        "state",
        cate_cookie,
        cate_key,
        cate_record,
        None,
    )?;
    check(
        cate_count(&final_cate, "claim", "spend_confirmations") >= 1
            && cate_count(&final_cate, "refund", "spend_confirmations") >= 1,
        "final CATE spends not confirmed",
    )?;
    println!(
        "PASS: cross-chain claim and refund; CATE recovery record: {}",
        cate_record.display()
    );
    Ok(())
}
