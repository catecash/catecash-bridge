//! End-to-end, RPC-backed rehearsal against a fresh local Solana validator.
//! The wrapper script creates the throwaway mint and loads the local-only SBF.

use std::{
    env, thread,
    time::{Duration, Instant},
};

use borsh::BorshDeserialize;
use catecash_solana_orderbook::{
    Asset, AssetKind, Instruction as OrderInstruction, Order, Registry, Status,
};
use sha2::{Digest, Sha256};
use solana_client::rpc_client::RpcClient;
use solana_sdk::{
    clock::Clock,
    commitment_config::CommitmentConfig,
    instruction::{AccountMeta, Instruction},
    native_token::LAMPORTS_PER_SOL,
    program_pack::Pack,
    pubkey::Pubkey,
    signature::{read_keypair_file, Keypair, Signature, Signer},
    system_instruction, system_program, sysvar,
    transaction::Transaction,
};
use spl_token::{
    instruction as token_instruction,
    state::{Account as TokenAccount, Mint},
};

const AMOUNT: u64 = 1_000_000;
const TOKEN_2022_ID: Pubkey = solana_sdk::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");

fn token_program() -> Pubkey {
    if env::var("CATE_LOCAL_TOKEN_PROGRAM").as_deref() == Ok("token2022") {
        TOKEN_2022_ID
    } else {
        spl_token::id()
    }
}

fn token_ix(mut instruction: Instruction) -> Instruction {
    instruction.program_id = token_program();
    instruction
}

fn admin_mode() -> bool {
    env::var("CATE_LOCAL_ADMIN_KEY").is_ok()
}

fn nft_mode() -> Option<String> {
    env::var("CATE_LOCAL_NFT_MODE").ok()
}

fn posted_amount() -> u64 {
    if nft_mode().is_some() {
        1
    } else {
        AMOUNT
    }
}

fn registry_address(program: Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"registry"], &program).0
}

fn asset_address(program: Pubkey, mint: Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"asset", mint.as_ref()], &program).0
}

fn require(ok: bool, reason: &str) -> Result<(), Box<dyn std::error::Error>> {
    if ok {
        Ok(())
    } else {
        Err(reason.into())
    }
}

fn send(
    rpc: &RpcClient,
    payer: &Keypair,
    others: &[&Keypair],
    instructions: Vec<Instruction>,
) -> Result<Signature, Box<dyn std::error::Error>> {
    let mut signers: Vec<&dyn Signer> = vec![payer];
    signers.extend(others.iter().map(|key| *key as &dyn Signer));
    let tx = Transaction::new_signed_with_payer(
        &instructions,
        Some(&payer.pubkey()),
        &signers,
        rpc.get_latest_blockhash()?,
    );
    Ok(rpc.send_and_confirm_transaction(&tx)?)
}

fn expect_failure(
    rpc: &RpcClient,
    payer: &Keypair,
    others: &[&Keypair],
    ix: Instruction,
    label: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    require(send(rpc, payer, others, vec![ix]).is_err(), label)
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

fn clock(rpc: &RpcClient) -> Result<Clock, Box<dyn std::error::Error>> {
    Ok(bincode::deserialize(
        &rpc.get_account_data(&sysvar::clock::id())?,
    )?)
}

fn token_balance(rpc: &RpcClient, address: Pubkey) -> Result<u64, Box<dyn std::error::Error>> {
    let data = rpc.get_account_data(&address)?;
    Ok(TokenAccount::unpack(&data[..TokenAccount::LEN])?.amount)
}

fn order(rpc: &RpcClient, address: Pubkey) -> Result<Order, Box<dyn std::error::Error>> {
    let data = rpc.get_account_data(&address)?;
    Ok(Order::deserialize(&mut &data[..])?)
}

fn post(
    program: Pubkey,
    maker: Pubkey,
    source: Pubkey,
    mint: Pubkey,
    id: [u8; 32],
    secret: [u8; 32],
    expiry: i64,
    deadline: i64,
) -> Instruction {
    let (order, vault, _) = addresses(program, maker, &id);
    let mut accounts = vec![
        AccountMeta::new(maker, true),
        AccountMeta::new(order, false),
        AccountMeta::new(vault, false),
        AccountMeta::new(source, false),
        AccountMeta::new_readonly(mint, false),
        AccountMeta::new_readonly(token_program(), false),
        AccountMeta::new_readonly(system_program::id(), false),
    ];
    if admin_mode() {
        accounts.push(AccountMeta::new_readonly(
            asset_address(program, mint),
            false,
        ));
    }
    ix(
        program,
        OrderInstruction::Post {
            id,
            cate_genesis: [4; 32],
            cate_atoms: if admin_mode() { posted_amount() } else { 10_000 },
            usdc_atoms: posted_amount(),
            maker_cate_claim_key: [2; 33],
            secret_hash: Sha256::digest(secret).into(),
            expiry,
            usdc_refund_time: deadline,
        },
        accounts,
    )
}

fn accept(
    program: Pubkey,
    taker: Pubkey,
    recipient: Pubkey,
    order: Pubkey,
    mint: Pubkey,
    refund_height: u32,
) -> Instruction {
    let mut accounts = vec![
        AccountMeta::new_readonly(taker, true),
        AccountMeta::new(order, false),
        AccountMeta::new_readonly(recipient, false),
    ];
    if admin_mode() {
        accounts.push(AccountMeta::new_readonly(
            asset_address(program, mint),
            false,
        ));
    }
    ix(
        program,
        OrderInstruction::Accept {
            cate_refund_key: [3; 33],
            cate_refund_height: refund_height,
        },
        accounts,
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
    let mut accounts = vec![
        AccountMeta::new_readonly(maker, true),
        AccountMeta::new(order, false),
        AccountMeta::new(vault, false),
        AccountMeta::new(destination, false),
        AccountMeta::new_readonly(mint, false),
        AccountMeta::new_readonly(authority, false),
        AccountMeta::new_readonly(token_program(), false),
        AccountMeta::new(maker, false),
    ];
    if admin_mode() {
        accounts.push(AccountMeta::new_readonly(
            asset_address(program, mint),
            false,
        ));
    }
    ix(program, data, accounts)
}

fn create_token_account(
    rpc: &RpcClient,
    payer: &Keypair,
    mint: Pubkey,
    owner: Pubkey,
) -> Result<Keypair, Box<dyn std::error::Error>> {
    let key = Keypair::new();
    send(
        rpc,
        payer,
        &[&key],
        vec![
            system_instruction::create_account(
                &payer.pubkey(),
                &key.pubkey(),
                rpc.get_minimum_balance_for_rent_exemption(TokenAccount::LEN)?,
                TokenAccount::LEN as u64,
                &token_program(),
            ),
            token_ix(token_instruction::initialize_account3(
                &spl_token::id(),
                &key.pubkey(),
                &mint,
                &owner,
            )?),
        ],
    )?;
    Ok(key)
}

fn run_nft_case(
    rpc: &RpcClient,
    payer: &Keypair,
    taker: &Keypair,
    program: Pubkey,
    mint: Pubkey,
    source: Pubkey,
    recipient: Pubkey,
    mode: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let now = clock(rpc)?.unix_timestamp;
    let id = [41; 32];
    let secret = [42; 32];
    let expiry = now + if mode == "refund" { 30 } else { 300 };
    let deadline = now + if mode == "refund" { 35 } else { 600 };
    send(
        rpc,
        payer,
        &[],
        vec![post(
            program,
            payer.pubkey(),
            source,
            mint,
            id,
            secret,
            expiry,
            deadline,
        )],
    )?;
    let (order_key, vault, _) = addresses(program, payer.pubkey(), &id);
    require(
        token_balance(rpc, source)? == 0 && token_balance(rpc, vault)? == 1,
        "NFT did not lock exactly once",
    )?;
    send(
        rpc,
        payer,
        &[taker],
        vec![accept(
            program,
            taker.pubkey(),
            recipient,
            order_key,
            mint,
            100,
        )],
    )?;
    let registry = registry_address(program);
    let asset = asset_address(program, mint);
    send(
        rpc,
        payer,
        &[],
        vec![ix(
            program,
            OrderInstruction::SetAssetEnabled { enabled: false },
            vec![
                AccountMeta::new_readonly(payer.pubkey(), true),
                AccountMeta::new_readonly(registry, false),
                AccountMeta::new(asset, false),
            ],
        )],
    )?;
    let (destination, action, expected_status) = if mode == "claim" {
        (
            recipient,
            OrderInstruction::Claim { secret },
            Status::Claimed,
        )
    } else {
        expect_failure(
            rpc,
            payer,
            &[],
            settle(
                program,
                payer.pubkey(),
                &id,
                mint,
                source,
                OrderInstruction::Refund,
            ),
            "early NFT refund unexpectedly succeeded",
        )?;
        let started = Instant::now();
        while clock(rpc)?.unix_timestamp < deadline {
            require(
                started.elapsed() < Duration::from_secs(60),
                "validator clock did not reach NFT refund deadline",
            )?;
            thread::sleep(Duration::from_secs(1));
        }
        (source, OrderInstruction::Refund, Status::Refunded)
    };
    send(
        rpc,
        payer,
        &[],
        vec![settle(
            program,
            payer.pubkey(),
            &id,
            mint,
            destination,
            action,
        )],
    )?;
    require(
        order(rpc, order_key)?.status == expected_status
            && token_balance(rpc, destination)? == 1
            && rpc.get_account(&vault).is_err(),
        "NFT settlement did not deliver exactly one token",
    )?;
    println!("PASS: local validator standard NFT {mode}; mint={mint} program={program}");
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    require(
        args.len() == 4,
        "usage: local_validator <loopback-rpc-url> <temporary-mint-keypair> <program-id>",
    )?;
    require(
        args[1].starts_with("http://127.0.0.1:") || args[1].starts_with("http://localhost:"),
        "RPC must be loopback",
    )?;
    let rpc = RpcClient::new_with_commitment(args[1].clone(), CommitmentConfig::confirmed());
    let mint = read_keypair_file(&args[2]).map_err(|e| format!("mint keypair: {e}"))?;
    let program: Pubkey = args[3].parse()?;
    let nft_case = nft_mode();
    require(
        nft_case
            .as_deref()
            .map_or(true, |value| value == "claim" || value == "refund"),
        "CATE_LOCAL_NFT_MODE must be claim or refund",
    )?;
    require(
        nft_case.is_none() || admin_mode(),
        "NFT test requires admin mode",
    )?;
    require(
        rpc.get_account(&program)?.executable,
        "local program is not executable",
    )?;
    let payer = match env::var("CATE_LOCAL_ADMIN_KEY") {
        Ok(path) => read_keypair_file(path).map_err(|e| format!("admin keypair: {e}"))?,
        Err(_) => Keypair::new(),
    };
    let taker = Keypair::new();
    let airdrop = rpc.request_airdrop(&payer.pubkey(), 20 * LAMPORTS_PER_SOL)?;
    let started = Instant::now();
    while rpc.get_balance(&payer.pubkey())? < 20 * LAMPORTS_PER_SOL {
        require(
            started.elapsed() < Duration::from_secs(30),
            "local airdrop timed out",
        )?;
        thread::sleep(Duration::from_millis(300));
    }
    println!("Local airdrop confirmed: {airdrop}");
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
                &token_program(),
            ),
            token_ix(token_instruction::initialize_mint2(
                &spl_token::id(),
                &mint.pubkey(),
                &payer.pubkey(),
                None,
                if nft_case.is_some() { 0 } else { 6 },
            )?),
        ],
    )?;
    let source = create_token_account(&rpc, &payer, mint.pubkey(), payer.pubkey())?;
    let recipient = create_token_account(&rpc, &payer, mint.pubkey(), taker.pubkey())?;
    send(
        &rpc,
        &payer,
        &[],
        vec![token_ix(token_instruction::mint_to(
            &spl_token::id(),
            &mint.pubkey(),
            &source.pubkey(),
            &payer.pubkey(),
            &[],
            if nft_case.is_some() { 1 } else { 2 * AMOUNT },
        )?)],
    )?;
    require(
        token_balance(&rpc, source.pubkey())? == if nft_case.is_some() { 1 } else { 2 * AMOUNT },
        "initial source balance",
    )?;
    require(
        token_balance(&rpc, recipient.pubkey())? == 0,
        "initial recipient balance",
    )?;

    if admin_mode() {
        let registry = registry_address(program);
        let asset = asset_address(program, mint.pubkey());
        send(
            &rpc,
            &payer,
            &[],
            vec![ix(
                program,
                OrderInstruction::InitializeRegistry,
                vec![
                    AccountMeta::new(payer.pubkey(), true),
                    AccountMeta::new(registry, false),
                    AccountMeta::new_readonly(system_program::id(), false),
                ],
            )],
        )?;
        let register = |admin: Pubkey| {
            ix(
                program,
                OrderInstruction::RegisterAsset {
                    kind: if nft_case.is_some() {
                        AssetKind::Nft
                    } else {
                        AssetKind::Fungible
                    },
                },
                vec![
                    AccountMeta::new(admin, true),
                    AccountMeta::new_readonly(registry, false),
                    AccountMeta::new(asset, false),
                    AccountMeta::new_readonly(mint.pubkey(), false),
                    AccountMeta::new_readonly(token_program(), false),
                    AccountMeta::new_readonly(system_program::id(), false),
                ],
            )
        };
        expect_failure(
            &rpc,
            &payer,
            &[&taker],
            register(taker.pubkey()),
            "non-admin asset registration unexpectedly succeeded",
        )?;
        if nft_case.is_some() {
            expect_failure(
                &rpc,
                &payer,
                &[],
                register(payer.pubkey()),
                "NFT with active mint authority unexpectedly registered",
            )?;
            send(
                &rpc,
                &payer,
                &[],
                vec![token_ix(token_instruction::set_authority(
                    &spl_token::id(),
                    &mint.pubkey(),
                    None,
                    token_instruction::AuthorityType::MintTokens,
                    &payer.pubkey(),
                    &[],
                )?)],
            )?;
        }
        send(&rpc, &payer, &[], vec![register(payer.pubkey())])?;
        let saved = Registry::try_from_slice(&rpc.get_account_data(&registry)?)?;
        let listed = Asset::try_from_slice(&rpc.get_account_data(&asset)?)?;
        require(
            saved.admin == payer.pubkey() && listed.mint == mint.pubkey() && listed.enabled,
            "admin registry or asset listing mismatch",
        )?;
        println!("Admin registered asset: {asset}");
    }

    if let Some(mode) = nft_case.as_deref() {
        run_nft_case(
            &rpc,
            &payer,
            &taker,
            program,
            mint.pubkey(),
            source.pubkey(),
            recipient.pubkey(),
            mode,
        )?;
        return Ok(());
    }

    let now = clock(&rpc)?.unix_timestamp;
    let claim_id = [21; 32];
    let refund_id = [22; 32];
    let claim_secret = [31; 32];
    let refund_secret = [32; 32];
    let claim_deadline = now + 600;
    let refund_deadline = now + 35;
    let mut wrong_program = post(
        program,
        payer.pubkey(),
        source.pubkey(),
        mint.pubkey(),
        [20; 32],
        [30; 32],
        now + 30,
        now + 35,
    );
    wrong_program.accounts[5].pubkey = if token_program() == spl_token::id() {
        TOKEN_2022_ID
    } else {
        spl_token::id()
    };
    expect_failure(
        &rpc,
        &payer,
        &[],
        wrong_program,
        "mint and token program mismatch unexpectedly succeeded",
    )?;
    if admin_mode() && nft_case.is_none() {
        let mut wrong_rate = post(program, payer.pubkey(), source.pubkey(), mint.pubkey(),
            [23; 32], [33; 32], now + 30, now + 35);
        let mut instruction = OrderInstruction::try_from_slice(&wrong_rate.data)?;
        if let OrderInstruction::Post { ref mut cate_atoms, .. } = instruction {
            *cate_atoms += 1;
        }
        wrong_rate.data = borsh::to_vec(&instruction)?;
        expect_failure(&rpc, &payer, &[], wrong_rate,
            "variable-rate swap unexpectedly succeeded")?;
        println!("Variable-rate swap rejected by program");
    }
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
            claim_secret,
            now + 300,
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
            refund_secret,
            now + 30,
            refund_deadline,
        )],
    )?;
    let (claim_order, claim_vault, _) = addresses(program, payer.pubkey(), &claim_id);
    let (refund_order, refund_vault, _) = addresses(program, payer.pubkey(), &refund_id);
    require(
        token_balance(&rpc, source.pubkey())? == 0,
        "post did not fund exact vault amounts",
    )?;
    require(
        token_balance(&rpc, claim_vault)? == AMOUNT && token_balance(&rpc, refund_vault)? == AMOUNT,
        "vault balances after post",
    )?;
    require(
        order(&rpc, claim_order)?.status == Status::Open
            && order(&rpc, refund_order)?.status == Status::Open,
        "posted order state",
    )?;
    println!("Two funded orders posted: {claim_order} {refund_order}");

    send(
        &rpc,
        &payer,
        &[&taker],
        vec![accept(
            program,
            taker.pubkey(),
            recipient.pubkey(),
            claim_order,
            mint.pubkey(),
            100,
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
            mint.pubkey(),
            101,
        )],
    )?;
    let claimed = order(&rpc, claim_order)?;
    let refundable = order(&rpc, refund_order)?;
    require(
        claimed.status == Status::Matched && refundable.status == Status::Matched,
        "acceptance state",
    )?;
    require(
        claimed.taker == taker.pubkey()
            && claimed.taker_usdc_account == recipient.pubkey()
            && claimed.usdc_refund_time == claim_deadline,
        "claim order binding",
    )?;
    require(
        refundable.taker == taker.pubkey()
            && refundable.taker_usdc_account == recipient.pubkey()
            && refundable.usdc_refund_time == refund_deadline,
        "refund order binding",
    )?;
    println!("Both orders accepted by a distinct taker; recipient and deadlines verified");

    if admin_mode() {
        let registry = registry_address(program);
        let asset = asset_address(program, mint.pubkey());
        send(
            &rpc,
            &payer,
            &[],
            vec![ix(
                program,
                OrderInstruction::SetAssetEnabled { enabled: false },
                vec![
                    AccountMeta::new_readonly(payer.pubkey(), true),
                    AccountMeta::new_readonly(registry, false),
                    AccountMeta::new(asset, false),
                ],
            )],
        )?;
        require(
            !Asset::try_from_slice(&rpc.get_account_data(&asset)?)?.enabled,
            "asset disable did not persist",
        )?;
        println!("Admin disabled asset; matched orders remain settleable");
    }

    expect_failure(
        &rpc,
        &payer,
        &[&taker],
        accept(
            program,
            taker.pubkey(),
            recipient.pubkey(),
            claim_order,
            mint.pubkey(),
            102,
        ),
        "duplicate accept unexpectedly succeeded",
    )?;
    expect_failure(
        &rpc,
        &payer,
        &[],
        settle(
            program,
            payer.pubkey(),
            &claim_id,
            mint.pubkey(),
            source.pubkey(),
            OrderInstruction::Cancel,
        ),
        "matched cancellation unexpectedly succeeded",
    )?;
    expect_failure(
        &rpc,
        &payer,
        &[],
        settle(
            program,
            payer.pubkey(),
            &claim_id,
            mint.pubkey(),
            recipient.pubkey(),
            OrderInstruction::Claim { secret: [33; 32] },
        ),
        "wrong secret unexpectedly succeeded",
    )?;
    expect_failure(
        &rpc,
        &payer,
        &[],
        settle(
            program,
            payer.pubkey(),
            &claim_id,
            mint.pubkey(),
            source.pubkey(),
            OrderInstruction::Claim {
                secret: claim_secret,
            },
        ),
        "recipient diversion unexpectedly succeeded",
    )?;
    expect_failure(
        &rpc,
        &payer,
        &[],
        settle(
            program,
            payer.pubkey(),
            &refund_id,
            mint.pubkey(),
            source.pubkey(),
            OrderInstruction::Refund,
        ),
        "early refund unexpectedly succeeded",
    )?;
    require(
        token_balance(&rpc, source.pubkey())? == 0 && token_balance(&rpc, recipient.pubkey())? == 0,
        "failed actions changed balances",
    )?;
    require(
        token_balance(&rpc, claim_vault)? == AMOUNT && token_balance(&rpc, refund_vault)? == AMOUNT,
        "failed actions changed escrow",
    )?;
    println!("Duplicate accept, matched cancel, wrong secret, diverted recipient, and early refund rejected");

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
                secret: claim_secret,
            },
        )],
    )?;
    require(
        order(&rpc, claim_order)?.status == Status::Claimed,
        "claim status",
    )?;
    require(
        token_balance(&rpc, recipient.pubkey())? == AMOUNT,
        "claim amount or recipient",
    )?;
    require(
        rpc.get_account(&claim_vault).is_err(),
        "claimed vault should be closed",
    )?;
    println!("Valid secret paid exactly {AMOUNT} mock base units to the bound recipient");

    let wait_started = Instant::now();
    while clock(&rpc)?.unix_timestamp < refund_deadline {
        require(
            wait_started.elapsed() < Duration::from_secs(60),
            "validator clock did not reach refund deadline",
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
    require(
        order(&rpc, refund_order)?.status == Status::Refunded,
        "refund status",
    )?;
    require(
        token_balance(&rpc, source.pubkey())? == AMOUNT,
        "refund amount or recipient",
    )?;
    require(
        token_balance(&rpc, recipient.pubkey())? == AMOUNT,
        "refund changed taker balance",
    )?;
    require(
        rpc.get_account(&refund_vault).is_err(),
        "refunded vault should be closed",
    )?;
    println!("Timed refund returned exactly {AMOUNT} mock base units to maker");
    if admin_mode() {
        let registry = registry_address(program);
        let asset = asset_address(program, mint.pubkey());
        let now = clock(&rpc)?.unix_timestamp;
        expect_failure(
            &rpc,
            &payer,
            &[],
            post(
                program,
                payer.pubkey(),
                source.pubkey(),
                mint.pubkey(),
                [23; 32],
                [33; 32],
                now + 30,
                now + 35,
            ),
            "disabled asset unexpectedly accepted a new order",
        )?;
        let set_enabled = |admin: Pubkey, enabled| {
            ix(
                program,
                OrderInstruction::SetAssetEnabled { enabled },
                vec![
                    AccountMeta::new_readonly(admin, true),
                    AccountMeta::new_readonly(registry, false),
                    AccountMeta::new(asset, false),
                ],
            )
        };
        expect_failure(
            &rpc,
            &payer,
            &[&taker],
            set_enabled(taker.pubkey(), true),
            "non-admin asset enable unexpectedly succeeded",
        )?;
        send(&rpc, &payer, &[], vec![set_enabled(payer.pubkey(), true)])?;
        require(
            Asset::try_from_slice(&rpc.get_account_data(&asset)?)?.enabled,
            "asset enable did not persist",
        )?;
        println!("Admin re-enabled asset");
        let successor = Keypair::new();
        send(
            &rpc,
            &payer,
            &[],
            vec![ix(
                program,
                OrderInstruction::ProposeAdmin {
                    new_admin: successor.pubkey(),
                },
                vec![
                    AccountMeta::new_readonly(payer.pubkey(), true),
                    AccountMeta::new(registry, false),
                ],
            )],
        )?;
        expect_failure(
            &rpc,
            &payer,
            &[&taker],
            ix(
                program,
                OrderInstruction::AcceptAdmin,
                vec![
                    AccountMeta::new_readonly(taker.pubkey(), true),
                    AccountMeta::new(registry, false),
                ],
            ),
            "non-successor accepted admin role",
        )?;
        send(
            &rpc,
            &payer,
            &[&successor],
            vec![ix(
                program,
                OrderInstruction::AcceptAdmin,
                vec![
                    AccountMeta::new_readonly(successor.pubkey(), true),
                    AccountMeta::new(registry, false),
                ],
            )],
        )?;
        expect_failure(
            &rpc,
            &payer,
            &[],
            set_enabled(payer.pubkey(), false),
            "old admin still controlled asset",
        )?;
        send(
            &rpc,
            &payer,
            &[&successor],
            vec![set_enabled(successor.pubkey(), false)],
        )?;
        require(
            !Asset::try_from_slice(&rpc.get_account_data(&asset)?)?.enabled,
            "new admin could not disable asset",
        )?;
        println!("Two-step admin rotation passed");
    }
    println!(
        "PASS: local validator claim and refund round trip; program={program} mint={}",
        mint.pubkey()
    );
    Ok(())
}
