use borsh::BorshDeserialize;
use catecash_solana_orderbook::{
    process_instruction, Instruction as OrderInstruction, Order, Status,
};
use sha2::{Digest, Sha256};
use solana_program::program_pack::Pack;
use solana_program_test::{processor, ProgramTest, ProgramTestContext};
use solana_sdk::{
    account::{Account, AccountSharedData},
    clock::Clock,
    instruction::{AccountMeta, Instruction},
    pubkey::Pubkey,
    rent::Rent,
    signature::{Keypair, Signer},
    system_program,
    transaction::Transaction,
};
use spl_token::state::{Account as TokenAccount, AccountState, Mint};

const MINT_ADDRESS: &str = "So11111111111111111111111111111111111111112";
const AMOUNT: u64 = 1_000_000;

fn token_account(mint: Pubkey, owner: Pubkey, amount: u64) -> AccountSharedData {
    let mut data = vec![0; TokenAccount::LEN];
    TokenAccount::pack(
        TokenAccount {
            mint,
            owner,
            amount,
            state: AccountState::Initialized,
            ..TokenAccount::default()
        },
        &mut data,
    )
    .unwrap();
    AccountSharedData::from(Account {
        lamports: Rent::default().minimum_balance(TokenAccount::LEN),
        data,
        owner: spl_token::id(),
        executable: false,
        rent_epoch: 0,
    })
}

fn instruction(
    program_id: Pubkey,
    data: OrderInstruction,
    accounts: Vec<AccountMeta>,
) -> Instruction {
    Instruction {
        program_id,
        accounts,
        data: borsh::to_vec(&data).unwrap(),
    }
}

async fn send(
    ctx: &mut ProgramTestContext,
    ix: Instruction,
    extra: &[&Keypair],
) -> Result<(), String> {
    let mut signers = vec![&ctx.payer];
    signers.extend_from_slice(extra);
    let tx = Transaction::new_signed_with_payer(
        &[ix],
        Some(&ctx.payer.pubkey()),
        &signers,
        ctx.last_blockhash,
    );
    let result = ctx
        .banks_client
        .process_transaction(tx)
        .await
        .map_err(|e| format!("{e:?}"));
    ctx.last_blockhash = ctx.banks_client.get_latest_blockhash().await.unwrap();
    result
}

struct Fixture {
    ctx: ProgramTestContext,
    program: Pubkey,
    mint: Pubkey,
    source: Pubkey,
    recipient: Pubkey,
    taker: Keypair,
}

async fn fixture() -> Fixture {
    let program = Pubkey::new_unique();
    let mint: Pubkey = MINT_ADDRESS.parse().unwrap();
    assert_eq!(
        Some(MINT_ADDRESS),
        option_env!("CATE_USDC_MINT"),
        "run tests with CATE_USDC_MINT set to the local fixture mint"
    );
    let mut test = ProgramTest::new(
        "catecash_solana_orderbook",
        program,
        processor!(process_instruction),
    );
    test.add_program(
        "spl_token",
        spl_token::id(),
        processor!(spl_token::processor::Processor::process),
    );
    let mut mint_data = vec![0; Mint::LEN];
    Mint::pack(
        Mint {
            decimals: 6,
            is_initialized: true,
            supply: AMOUNT,
            ..Mint::default()
        },
        &mut mint_data,
    )
    .unwrap();
    test.add_account(
        mint,
        Account {
            lamports: Rent::default().minimum_balance(Mint::LEN),
            data: mint_data,
            owner: spl_token::id(),
            executable: false,
            rent_epoch: 0,
        },
    );
    let mut ctx = test.start_with_context().await;
    let source = Pubkey::new_unique();
    let recipient = Pubkey::new_unique();
    let taker = Keypair::new();
    ctx.set_account(&source, &token_account(mint, ctx.payer.pubkey(), AMOUNT));
    ctx.set_account(&recipient, &token_account(mint, taker.pubkey(), 0));
    ctx.set_account(
        &taker.pubkey(),
        &AccountSharedData::from(Account {
            lamports: 1_000_000,
            data: vec![],
            owner: system_program::id(),
            executable: false,
            rent_epoch: 0,
        }),
    );
    Fixture {
        ctx,
        program,
        mint,
        source,
        recipient,
        taker,
    }
}

fn addresses(program: Pubkey, maker: Pubkey, id: &[u8; 32]) -> (Pubkey, Pubkey, Pubkey) {
    let (order, _) = Pubkey::find_program_address(&[b"order", maker.as_ref(), id], &program);
    let (vault, _) = Pubkey::find_program_address(&[b"vault", order.as_ref()], &program);
    let (authority, _) = Pubkey::find_program_address(&[b"authority", order.as_ref()], &program);
    (order, vault, authority)
}

fn post_ix(f: &Fixture, id: [u8; 32], secret: [u8; 32], expiry: i64, deadline: i64) -> Instruction {
    let maker = f.ctx.payer.pubkey();
    let (order, vault, _) = addresses(f.program, maker, &id);
    instruction(
        f.program,
        OrderInstruction::Post {
            id,
            cate_genesis: [4; 32],
            cate_atoms: 10_000,
            usdc_atoms: AMOUNT,
            maker_cate_claim_key: [2; 33],
            secret_hash: Sha256::digest(secret).into(),
            expiry,
            usdc_refund_time: deadline,
        },
        vec![
            AccountMeta::new(maker, true),
            AccountMeta::new(order, false),
            AccountMeta::new(vault, false),
            AccountMeta::new(f.source, false),
            AccountMeta::new_readonly(f.mint, false),
            AccountMeta::new_readonly(spl_token::id(), false),
            AccountMeta::new_readonly(system_program::id(), false),
        ],
    )
}

fn settle_ix(
    f: &Fixture,
    id: [u8; 32],
    data: OrderInstruction,
    destination: Pubkey,
) -> Instruction {
    let maker = f.ctx.payer.pubkey();
    let (order, vault, authority) = addresses(f.program, maker, &id);
    instruction(
        f.program,
        data,
        vec![
            AccountMeta::new_readonly(maker, true),
            AccountMeta::new(order, false),
            AccountMeta::new(vault, false),
            AccountMeta::new(destination, false),
            AccountMeta::new_readonly(f.mint, false),
            AccountMeta::new_readonly(authority, false),
            AccountMeta::new_readonly(spl_token::id(), false),
            AccountMeta::new(maker, false),
        ],
    )
}

async fn read_order(f: &mut Fixture, id: [u8; 32]) -> Order {
    let (order, _, _) = addresses(f.program, f.ctx.payer.pubkey(), &id);
    let account = f
        .ctx
        .banks_client
        .get_account(order)
        .await
        .unwrap()
        .unwrap();
    Order::deserialize(&mut &account.data[..]).unwrap()
}

async fn token_balance(f: &mut Fixture, address: Pubkey) -> u64 {
    let account = f
        .ctx
        .banks_client
        .get_account(address)
        .await
        .unwrap()
        .unwrap();
    TokenAccount::unpack(&account.data).unwrap().amount
}

#[cfg(not(feature = "local-validator"))]
#[tokio::test]
async fn refund_buffer_accepts_six_hours_and_rejects_less() {
    let mut f = fixture().await;
    let now = f
        .ctx
        .banks_client
        .get_sysvar::<Clock>()
        .await
        .unwrap()
        .unix_timestamp;
    let expiry = now + 3600;
    let id = [42; 32];
    let secret = [43; 32];
    let too_early = post_ix(&f, id, secret, expiry, expiry + 6 * 3600 - 1);
    assert!(send(&mut f.ctx, too_early, &[]).await.is_err());
    let allowed = post_ix(&f, id, secret, expiry, expiry + 6 * 3600);
    send(&mut f.ctx, allowed, &[]).await.unwrap();
    assert_eq!(
        read_order(&mut f, id).await.usdc_refund_time,
        expiry + 6 * 3600
    );
}

#[tokio::test]
async fn funded_bid_acceptance_and_claim_are_bound_to_recipient() {
    let mut f = fixture().await;
    let now = f
        .ctx
        .banks_client
        .get_sysvar::<Clock>()
        .await
        .unwrap()
        .unix_timestamp;
    let id = [9; 32];
    let secret = [7; 32];
    let ix = post_ix(&f, id, secret, now + 3600, now + 90_000);
    send(&mut f.ctx, ix, &[]).await.unwrap();
    let source = f.source;
    assert_eq!(token_balance(&mut f, source).await, 0);
    let duplicate_post = post_ix(&f, id, secret, now + 3601, now + 90_001);
    assert!(send(&mut f.ctx, duplicate_post, &[]).await.is_err());
    let (order, vault, _) = addresses(f.program, f.ctx.payer.pubkey(), &id);
    assert_eq!(token_balance(&mut f, vault).await, AMOUNT);
    let accept = instruction(
        f.program,
        OrderInstruction::Accept {
            cate_refund_key: [3; 33],
            cate_refund_height: 100,
        },
        vec![
            AccountMeta::new_readonly(f.taker.pubkey(), true),
            AccountMeta::new(order, false),
            AccountMeta::new_readonly(f.recipient, false),
        ],
    );
    send(&mut f.ctx, accept, &[&f.taker]).await.unwrap();
    let cancel_after_match = settle_ix(&f, id, OrderInstruction::Cancel, f.source);
    assert!(send(&mut f.ctx, cancel_after_match, &[]).await.is_err());
    let duplicate = instruction(
        f.program,
        OrderInstruction::Accept {
            cate_refund_key: [3; 33],
            cate_refund_height: 101,
        },
        vec![
            AccountMeta::new_readonly(f.taker.pubkey(), true),
            AccountMeta::new(order, false),
            AccountMeta::new_readonly(f.recipient, false),
        ],
    );
    assert!(send(&mut f.ctx, duplicate, &[&f.taker]).await.is_err());
    assert_eq!(read_order(&mut f, id).await.status, Status::Matched);
    let wrong = settle_ix(
        &f,
        id,
        OrderInstruction::Claim { secret: [8; 32] },
        f.recipient,
    );
    assert!(send(&mut f.ctx, wrong, &[]).await.is_err());
    let diverted = settle_ix(&f, id, OrderInstruction::Claim { secret }, f.source);
    assert!(send(&mut f.ctx, diverted, &[]).await.is_err());
    let claim = settle_ix(&f, id, OrderInstruction::Claim { secret }, f.recipient);
    send(&mut f.ctx, claim, &[]).await.unwrap();
    let recipient = f.recipient;
    assert_eq!(token_balance(&mut f, recipient).await, AMOUNT);
    assert_eq!(read_order(&mut f, id).await.status, Status::Claimed);
}

#[tokio::test]
async fn unmatched_cancellation_returns_exact_funds() {
    let mut f = fixture().await;
    let now = f
        .ctx
        .banks_client
        .get_sysvar::<Clock>()
        .await
        .unwrap()
        .unix_timestamp;
    let id = [10; 32];
    let ix = post_ix(&f, id, [5; 32], now + 3600, now + 90_000);
    send(&mut f.ctx, ix, &[]).await.unwrap();
    let cancel = settle_ix(&f, id, OrderInstruction::Cancel, f.source);
    send(&mut f.ctx, cancel, &[]).await.unwrap();
    let source = f.source;
    assert_eq!(token_balance(&mut f, source).await, AMOUNT);
    assert_eq!(read_order(&mut f, id).await.status, Status::Cancelled);
}

#[tokio::test]
async fn matched_order_refunds_only_after_deadline() {
    let mut f = fixture().await;
    let mut clock = f.ctx.banks_client.get_sysvar::<Clock>().await.unwrap();
    let now = clock.unix_timestamp;
    let id = [11; 32];
    let deadline = now + 3600 + 6 * 3600;
    let ix = post_ix(&f, id, [6; 32], now + 3600, deadline);
    send(&mut f.ctx, ix, &[]).await.unwrap();
    let (order, _, _) = addresses(f.program, f.ctx.payer.pubkey(), &id);
    let accept = instruction(
        f.program,
        OrderInstruction::Accept {
            cate_refund_key: [3; 33],
            cate_refund_height: 100,
        },
        vec![
            AccountMeta::new_readonly(f.taker.pubkey(), true),
            AccountMeta::new(order, false),
            AccountMeta::new_readonly(f.recipient, false),
        ],
    );
    send(&mut f.ctx, accept, &[&f.taker]).await.unwrap();
    let early = settle_ix(&f, id, OrderInstruction::Refund, f.source);
    assert!(send(&mut f.ctx, early, &[]).await.is_err());
    assert_eq!(read_order(&mut f, id).await.status, Status::Matched);
    clock.unix_timestamp = deadline;
    f.ctx.set_sysvar(&clock);
    let mut refund = settle_ix(&f, id, OrderInstruction::Refund, f.source);
    refund
        .accounts
        .push(AccountMeta::new_readonly(Pubkey::new_unique(), false));
    send(&mut f.ctx, refund, &[]).await.unwrap();
    let source = f.source;
    assert_eq!(token_balance(&mut f, source).await, AMOUNT);
    assert_eq!(read_order(&mut f, id).await.status, Status::Refunded);
}

#[tokio::test]
async fn unsolicited_vault_tokens_cannot_block_exact_claim() {
    let mut f = fixture().await;
    let now = f
        .ctx
        .banks_client
        .get_sysvar::<Clock>()
        .await
        .unwrap()
        .unix_timestamp;
    let id = [12; 32];
    let secret = [13; 32];
    let ix = post_ix(&f, id, secret, now + 3600, now + 90_000);
    send(&mut f.ctx, ix, &[]).await.unwrap();
    let (order, vault, authority) = addresses(f.program, f.ctx.payer.pubkey(), &id);
    // Emulate a third-party token transfer into the public vault address.
    f.ctx
        .set_account(&vault, &token_account(f.mint, authority, AMOUNT + 7));
    let accept = instruction(
        f.program,
        OrderInstruction::Accept {
            cate_refund_key: [3; 33],
            cate_refund_height: 100,
        },
        vec![
            AccountMeta::new_readonly(f.taker.pubkey(), true),
            AccountMeta::new(order, false),
            AccountMeta::new_readonly(f.recipient, false),
        ],
    );
    send(&mut f.ctx, accept, &[&f.taker]).await.unwrap();
    let claim = settle_ix(&f, id, OrderInstruction::Claim { secret }, f.recipient);
    send(&mut f.ctx, claim, &[]).await.unwrap();
    let recipient = f.recipient;
    assert_eq!(token_balance(&mut f, recipient).await, AMOUNT);
    assert_eq!(token_balance(&mut f, vault).await, 7);
    assert_eq!(read_order(&mut f, id).await.status, Status::Claimed);
    let maker = f.ctx.payer.pubkey();
    let recover = instruction(
        f.program,
        OrderInstruction::RecoverSurplus,
        vec![
            AccountMeta::new(maker, true),
            AccountMeta::new_readonly(order, false),
            AccountMeta::new(vault, false),
            AccountMeta::new(f.source, false),
            AccountMeta::new_readonly(f.mint, false),
            AccountMeta::new_readonly(authority, false),
            AccountMeta::new_readonly(spl_token::id(), false),
        ],
    );
    send(&mut f.ctx, recover, &[]).await.unwrap();
    let source = f.source;
    assert_eq!(token_balance(&mut f, source).await, 7);
    assert!(f
        .ctx
        .banks_client
        .get_account(vault)
        .await
        .unwrap()
        .is_none());
}
