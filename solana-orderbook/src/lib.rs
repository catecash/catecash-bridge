#![allow(unexpected_cfgs)]

use borsh::{BorshDeserialize, BorshSerialize};
use sha2::{Digest, Sha256};
use solana_program::{
    account_info::{next_account_info, AccountInfo},
    entrypoint::ProgramResult,
    instruction::Instruction as SolanaInstruction,
    program::{invoke, invoke_signed},
    program_error::ProgramError,
    program_pack::Pack,
    pubkey::Pubkey,
    rent::Rent,
    system_instruction,
    sysvar::{clock::Clock, Sysvar},
};
use spl_token::{
    instruction as token_instruction,
    state::{Account as TokenAccount, Mint},
};

#[cfg(not(feature = "no-entrypoint"))]
solana_program::entrypoint!(process_instruction);

const ORDER_SEED: &[u8] = b"order";
const VAULT_SEED: &[u8] = b"vault";
const AUTH_SEED: &[u8] = b"authority";
const REGISTRY_SEED: &[u8] = b"registry";
const ASSET_SEED: &[u8] = b"asset";
const REGISTRY_SPACE: usize = 65;
const ASSET_SPACE: usize = 67;
// Fixed Borsh layout, including the status tag and reserved matched fields.
const ORDER_SPACE: usize = 360;
const MAX_ORDER_LIFETIME: i64 = 30 * 24 * 60 * 60;
#[cfg(not(feature = "local-validator"))]
const MIN_ACCEPT_WINDOW: i64 = 60 * 60;
#[cfg(not(feature = "local-validator"))]
const MIN_REFUND_BUFFER: i64 = 6 * 60 * 60;
// Short clocks are exclusively for an isolated validator with a fresh mock mint.
#[cfg(feature = "local-validator")]
const MIN_ACCEPT_WINDOW: i64 = 2;
#[cfg(feature = "local-validator")]
const MIN_REFUND_BUFFER: i64 = 3;

const TOKEN_2022_ID: Pubkey =
    solana_program::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");

// Build-time allowlist: mint@legacy or mint@token2022, comma separated.
// The old single-USDC setting remains valid for existing isolated builds.
// Changing this policy requires a reviewed program upgrade, not a user instruction.
fn approved_token_program(mint: &Pubkey) -> Result<Pubkey, ProgramError> {
    if let Some(list) = option_env!("CATE_ALLOWED_MINTS") {
        require(!list.is_empty() && list.split(',').count() <= 8)?;
        let mut found = None;
        for item in list.split(',') {
            let (address, kind) = item.split_once('@').ok_or(ProgramError::InvalidArgument)?;
            let address: Pubkey = address.parse().map_err(|_| ProgramError::InvalidArgument)?;
            let program = match kind {
                "legacy" => spl_token::id(),
                "token2022" => TOKEN_2022_ID,
                _ => return Err(ProgramError::InvalidArgument),
            };
            if &address == mint {
                require(found.is_none())?;
                found = Some(program);
            }
        }
        return found.ok_or(ProgramError::InvalidArgument);
    }
    let usdc: Pubkey = option_env!("CATE_USDC_MINT")
        .ok_or(ProgramError::InvalidArgument)?
        .parse()
        .map_err(|_| ProgramError::InvalidArgument)?;
    require(&usdc == mint)?;
    Ok(spl_token::id())
}

fn initial_admin() -> Result<Option<Pubkey>, ProgramError> {
    option_env!("CATE_ADMIN_PUBKEY")
        .map(|value| value.parse().map_err(|_| ProgramError::InvalidArgument))
        .transpose()
}

// Registry-mode builds are bound to one exact mint. A missing value makes a
// deployment inert for new orders rather than accepting an arbitrary listing.
fn sole_trading_mint() -> Result<Pubkey, ProgramError> {
    option_env!("CATE_ONLY_MINT")
        .ok_or(ProgramError::InvalidArgument)?
        .parse()
        .map_err(|_| ProgramError::InvalidArgument)
}

// Catecash has eight decimals and the sole Catecoin mint has six.
// 100 Catecoin per 1 Catecash therefore means equal base-unit amounts.
fn fixed_swap_amounts(cate_atoms: u64, token_atoms: u64, token_decimals: u8) -> ProgramResult {
    require(token_decimals == 6 && cate_atoms > 0 && cate_atoms == token_atoms)
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetKind {
    Fungible,
    Nft,
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Registry {
    pub version: u8,
    pub admin: Pubkey,
    pub pending_admin: Pubkey,
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub version: u8,
    pub mint: Pubkey,
    pub token_program: Pubkey,
    pub kind: AssetKind,
    pub enabled: bool,
}

// The base instruction layouts are shared by the legacy and Token-2022 programs.
fn for_token_program(mut instruction: SolanaInstruction, program: Pubkey) -> SolanaInstruction {
    instruction.program_id = program;
    instruction
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub enum Instruction {
    Post {
        id: [u8; 32],
        cate_genesis: [u8; 32],
        cate_atoms: u64,
        usdc_atoms: u64,
        maker_cate_claim_key: [u8; 33],
        secret_hash: [u8; 32],
        expiry: i64,
        usdc_refund_time: i64,
    },
    Accept {
        cate_refund_key: [u8; 33],
        cate_refund_height: u32,
    },
    Cancel,
    Claim {
        secret: [u8; 32],
    },
    Refund,
    RecoverSurplus,
    InitializeRegistry,
    ProposeAdmin {
        new_admin: Pubkey,
    },
    AcceptAdmin,
    RegisterAsset {
        kind: AssetKind,
    },
    SetAssetEnabled {
        enabled: bool,
    },
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Open,
    Matched,
    Claimed,
    Cancelled,
    Refunded,
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub version: u8,
    pub status: Status,
    pub id: [u8; 32],
    pub maker: Pubkey,
    pub mint: Pubkey,
    pub vault: Pubkey,
    pub cate_genesis: [u8; 32],
    pub cate_atoms: u64,
    pub usdc_atoms: u64,
    pub maker_cate_claim_key: [u8; 33],
    pub secret_hash: [u8; 32],
    pub expiry: i64,
    pub usdc_refund_time: i64,
    pub taker: Pubkey,
    pub taker_usdc_account: Pubkey,
    pub cate_refund_key: [u8; 33],
    pub cate_refund_height: u32,
}

fn invalid() -> ProgramError {
    ProgramError::InvalidArgument
}
fn require(test: bool) -> ProgramResult {
    if test {
        Ok(())
    } else {
        Err(invalid())
    }
}
fn key_is_compressed(key: &[u8; 33]) -> bool {
    (key[0] == 2 || key[0] == 3) && key[1..].iter().any(|b| *b != 0)
}

fn load_registry(account: &AccountInfo, program_id: &Pubkey) -> Result<Registry, ProgramError> {
    let (expected, _) = Pubkey::find_program_address(&[REGISTRY_SEED], program_id);
    require(
        account.key == &expected
            && account.owner == program_id
            && account.data_len() == REGISTRY_SPACE,
    )?;
    let value = Registry::try_from_slice(&account.try_borrow_data()?)
        .map_err(|_| ProgramError::InvalidAccountData)?;
    require(value.version == 1 && value.admin != Pubkey::default())?;
    Ok(value)
}

fn save_registry(account: &AccountInfo, value: &Registry) -> ProgramResult {
    let bytes = borsh::to_vec(value).map_err(|_| ProgramError::InvalidAccountData)?;
    require(bytes.len() == REGISTRY_SPACE)?;
    account.try_borrow_mut_data()?.copy_from_slice(&bytes);
    Ok(())
}

fn load_asset(
    account: &AccountInfo,
    program_id: &Pubkey,
    mint: &Pubkey,
    enabled: bool,
) -> Result<Asset, ProgramError> {
    let (expected, _) = Pubkey::find_program_address(&[ASSET_SEED, mint.as_ref()], program_id);
    require(
        account.key == &expected
            && account.owner == program_id
            && account.data_len() == ASSET_SPACE,
    )?;
    let value = Asset::try_from_slice(&account.try_borrow_data()?)
        .map_err(|_| ProgramError::InvalidAccountData)?;
    require(value.version == 1 && &value.mint == mint && (!enabled || value.enabled))?;
    require(value.token_program == spl_token::id() || value.token_program == TOKEN_2022_ID)?;
    Ok(value)
}

fn asset_policy(
    program_id: &Pubkey,
    mint: &Pubkey,
    asset: Option<&AccountInfo>,
    enabled: bool,
) -> Result<(Pubkey, AssetKind), ProgramError> {
    if initial_admin()?.is_some() {
        if enabled {
            require(mint == &sole_trading_mint()?)?;
        }
        let asset = load_asset(
            asset.ok_or(ProgramError::NotEnoughAccountKeys)?,
            program_id,
            mint,
            enabled,
        )?;
        Ok((asset.token_program, asset.kind))
    } else {
        Ok((approved_token_program(mint)?, AssetKind::Fungible))
    }
}

fn validate_nft(mint: &Mint, amount: u64) -> ProgramResult {
    require(
        mint.decimals == 0
            && mint.supply == 1
            && amount == 1
            && mint.mint_authority.is_none()
            && mint.freeze_authority.is_none(),
    )
}

fn load_order(account: &AccountInfo, program_id: &Pubkey) -> Result<Order, ProgramError> {
    require(account.owner == program_id && account.data_len() == ORDER_SPACE)?;
    let data = account.try_borrow_data()?;
    let order = Order::deserialize(&mut &data[..]).map_err(|_| ProgramError::InvalidAccountData)?;
    require(order.version == 1)?;
    let (expected, _) =
        Pubkey::find_program_address(&[ORDER_SEED, order.maker.as_ref(), &order.id], program_id);
    require(account.key == &expected)?;
    let (vault, _) = Pubkey::find_program_address(&[VAULT_SEED, account.key.as_ref()], program_id);
    require(order.vault == vault)?;
    Ok(order)
}

fn save_order(account: &AccountInfo, order: &Order) -> ProgramResult {
    let bytes = borsh::to_vec(order).map_err(|_| ProgramError::InvalidAccountData)?;
    require(bytes.len() <= ORDER_SPACE)?;
    let mut data = account.try_borrow_mut_data()?;
    data.fill(0);
    data[..bytes.len()].copy_from_slice(&bytes);
    Ok(())
}

fn checked_token(
    account: &AccountInfo,
    mint: &Pubkey,
    authority: &Pubkey,
    token_program: &Pubkey,
) -> Result<TokenAccount, ProgramError> {
    require(account.owner == token_program && account.data_len() >= TokenAccount::LEN)?;
    let data = account.try_borrow_data()?;
    let token = TokenAccount::unpack(&data[..TokenAccount::LEN])?;
    require(&token.mint == mint && &token.owner == authority)?;
    Ok(token)
}

fn mint_state(mint: &AccountInfo, token_program: &Pubkey) -> Result<Mint, ProgramError> {
    require(mint.owner == token_program && mint.data_len() >= Mint::LEN)?;
    let data = mint.try_borrow_data()?;
    Mint::unpack(&data[..Mint::LEN])
}

// Accept plain mints and Token-2022 metadata-only mints. Extensions that can
// seize, block, or change transfer amounts are unsuitable for this vault.
fn safe_mint_extensions(data: &[u8], token_program: &Pubkey) -> ProgramResult {
    if token_program == &spl_token::id() || data.len() == Mint::LEN {
        return require(data.len() == Mint::LEN);
    }
    require(
        token_program == &TOKEN_2022_ID
            && data.len() >= 166
            && data[82..165].iter().all(|byte| *byte == 0)
            && data[165] == 1,
    )?;
    let mut position = 166;
    while position < data.len() {
        require(position + 4 <= data.len())?;
        let kind = u16::from_le_bytes([data[position], data[position + 1]]);
        let size = u16::from_le_bytes([data[position + 2], data[position + 3]]) as usize;
        position += 4;
        if kind == 0 {
            return require(size == 0 && data[position..].iter().all(|byte| *byte == 0));
        }
        require((kind == 18 || kind == 19) && position + size <= data.len())?;
        position += size;
    }
    Ok(())
}

#[cfg(test)]
mod mint_policy_tests {
    use super::*;

    #[test]
    fn fixed_swap_is_exactly_one_hundred_catecoin_per_catecash() {
        assert!(fixed_swap_amounts(100_000_000, 100_000_000, 6).is_ok());
        assert!(fixed_swap_amounts(1, 1, 6).is_ok());
        for (cate, token, decimals) in [(100_000_000, 99_999_999, 6),
            (100_000_000, 100_000_001, 6), (0, 0, 6), (100, 100, 9)] {
            assert!(fixed_swap_amounts(cate, token, decimals).is_err());
        }
    }

    #[test]
    fn actual_mainnet_pump_mint_uses_supported_transfer_extensions() {
        // Finalized public account data for 4kSh...pump, captured on 2026-11-28.
        let data = include_bytes!("../tests/fixtures/mainnet-4ksh-mint.bin");
        assert_eq!(data.len(), 410);
        let mint = Mint::unpack(&data[..Mint::LEN]).unwrap();
        assert_eq!(mint.decimals, 6);
        assert!(mint.mint_authority.is_none() && mint.freeze_authority.is_none());
        assert!(safe_mint_extensions(data, &TOKEN_2022_ID).is_ok());
    }

    #[test]
    fn token_2022_metadata_only_is_allowed() {
        let mut mint = vec![0; 166];
        mint[165] = 1;
        mint.extend_from_slice(&18u16.to_le_bytes());
        mint.extend_from_slice(&1u16.to_le_bytes());
        mint.push(1);
        mint.extend_from_slice(&19u16.to_le_bytes());
        mint.extend_from_slice(&1u16.to_le_bytes());
        mint.push(2);
        assert!(safe_mint_extensions(&mint, &TOKEN_2022_ID).is_ok());
        for extension in [1u16, 12, 14, 16] {
            mint[166..168].copy_from_slice(&extension.to_le_bytes());
            assert!(safe_mint_extensions(&mint, &TOKEN_2022_ID).is_err());
        }
    }

    #[test]
    fn malformed_extension_data_is_rejected() {
        let mut mint = vec![0; 166];
        mint[165] = 1;
        mint.extend_from_slice(&18u16.to_le_bytes());
        mint.extend_from_slice(&2u16.to_le_bytes());
        mint.push(1);
        assert!(safe_mint_extensions(&mint, &TOKEN_2022_ID).is_err());
        assert!(safe_mint_extensions(&mint, &spl_token::id()).is_err());
    }
}

fn initialize_registry(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let mut ai = accounts.iter();
    let admin = next_account_info(&mut ai)?;
    let registry = next_account_info(&mut ai)?;
    let system = next_account_info(&mut ai)?;
    require(
        admin.is_signer
            && admin.is_writable
            && registry.is_writable
            && Some(*admin.key) == initial_admin()?
            && system.key == &solana_program::system_program::id(),
    )?;
    let (expected, bump) = Pubkey::find_program_address(&[REGISTRY_SEED], program_id);
    require(registry.key == &expected)?;
    invoke_signed(
        &system_instruction::create_account(
            admin.key,
            registry.key,
            Rent::get()?.minimum_balance(REGISTRY_SPACE),
            REGISTRY_SPACE as u64,
            program_id,
        ),
        &[admin.clone(), registry.clone(), system.clone()],
        &[&[REGISTRY_SEED, &[bump]]],
    )?;
    save_registry(
        registry,
        &Registry {
            version: 1,
            admin: *admin.key,
            pending_admin: Pubkey::default(),
        },
    )
}

fn propose_admin(
    program_id: &Pubkey,
    accounts: &[AccountInfo],
    new_admin: Pubkey,
) -> ProgramResult {
    let mut ai = accounts.iter();
    let signer = next_account_info(&mut ai)?;
    let registry_account = next_account_info(&mut ai)?;
    let mut registry = load_registry(registry_account, program_id)?;
    require(
        signer.is_signer
            && registry_account.is_writable
            && signer.key == &registry.admin
            && new_admin != Pubkey::default()
            && new_admin != registry.admin,
    )?;
    registry.pending_admin = new_admin;
    save_registry(registry_account, &registry)
}

fn accept_admin(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let mut ai = accounts.iter();
    let signer = next_account_info(&mut ai)?;
    let registry_account = next_account_info(&mut ai)?;
    let mut registry = load_registry(registry_account, program_id)?;
    require(
        signer.is_signer
            && registry_account.is_writable
            && signer.key == &registry.pending_admin
            && registry.pending_admin != Pubkey::default(),
    )?;
    registry.admin = registry.pending_admin;
    registry.pending_admin = Pubkey::default();
    save_registry(registry_account, &registry)
}

fn register_asset(program_id: &Pubkey, accounts: &[AccountInfo], kind: AssetKind) -> ProgramResult {
    let mut ai = accounts.iter();
    let admin = next_account_info(&mut ai)?;
    let registry_account = next_account_info(&mut ai)?;
    let asset_account = next_account_info(&mut ai)?;
    let mint = next_account_info(&mut ai)?;
    let token_program = next_account_info(&mut ai)?;
    let system = next_account_info(&mut ai)?;
    let registry = load_registry(registry_account, program_id)?;
    require(
        admin.is_signer
            && admin.is_writable
            && asset_account.is_writable
            && admin.key == &registry.admin
            && mint.key == &sole_trading_mint()?
            && system.key == &solana_program::system_program::id()
            && (token_program.key == &spl_token::id() || token_program.key == &TOKEN_2022_ID),
    )?;
    let state = mint_state(mint, token_program.key)?;
    safe_mint_extensions(&mint.try_borrow_data()?, token_program.key)?;
    if kind == AssetKind::Nft {
        validate_nft(&state, 1)?;
    }
    let (expected, bump) =
        Pubkey::find_program_address(&[ASSET_SEED, mint.key.as_ref()], program_id);
    require(asset_account.key == &expected)?;
    invoke_signed(
        &system_instruction::create_account(
            admin.key,
            asset_account.key,
            Rent::get()?.minimum_balance(ASSET_SPACE),
            ASSET_SPACE as u64,
            program_id,
        ),
        &[admin.clone(), asset_account.clone(), system.clone()],
        &[&[ASSET_SEED, mint.key.as_ref(), &[bump]]],
    )?;
    let bytes = borsh::to_vec(&Asset {
        version: 1,
        mint: *mint.key,
        token_program: *token_program.key,
        kind,
        enabled: true,
    })
    .map_err(|_| ProgramError::InvalidAccountData)?;
    require(bytes.len() == ASSET_SPACE)?;
    asset_account.try_borrow_mut_data()?.copy_from_slice(&bytes);
    Ok(())
}

fn set_asset_enabled(
    program_id: &Pubkey,
    accounts: &[AccountInfo],
    enabled: bool,
) -> ProgramResult {
    let mut ai = accounts.iter();
    let admin = next_account_info(&mut ai)?;
    let registry_account = next_account_info(&mut ai)?;
    let asset_account = next_account_info(&mut ai)?;
    let registry = load_registry(registry_account, program_id)?;
    require(admin.is_signer && asset_account.is_writable && admin.key == &registry.admin)?;
    require(asset_account.owner == program_id && asset_account.data_len() == ASSET_SPACE)?;
    let current = Asset::try_from_slice(&asset_account.try_borrow_data()?)
        .map_err(|_| ProgramError::InvalidAccountData)?;
    let mut asset = load_asset(asset_account, program_id, &current.mint, false)?;
    asset.enabled = enabled;
    let bytes = borsh::to_vec(&asset).map_err(|_| ProgramError::InvalidAccountData)?;
    asset_account.try_borrow_mut_data()?.copy_from_slice(&bytes);
    Ok(())
}

pub fn process_instruction(
    program_id: &Pubkey,
    accounts: &[AccountInfo],
    input: &[u8],
) -> ProgramResult {
    let instruction =
        Instruction::try_from_slice(input).map_err(|_| ProgramError::InvalidInstructionData)?;
    match instruction {
        Instruction::Post {
            id,
            cate_genesis,
            cate_atoms,
            usdc_atoms,
            maker_cate_claim_key,
            secret_hash,
            expiry,
            usdc_refund_time,
        } => {
            // maker, order PDA, vault PDA, maker token, mint, token program, system program
            let mut ai = accounts.iter();
            let maker = next_account_info(&mut ai)?;
            let order_account = next_account_info(&mut ai)?;
            let vault = next_account_info(&mut ai)?;
            let maker_token = next_account_info(&mut ai)?;
            let mint = next_account_info(&mut ai)?;
            let token_program = next_account_info(&mut ai)?;
            let system = next_account_info(&mut ai)?;
            let asset_account = ai.next();
            let (approved_program, kind) = asset_policy(program_id, mint.key, asset_account, true)?;
            require(
                maker.is_signer
                    && maker.is_writable
                    && order_account.is_writable
                    && vault.is_writable
                    && maker_token.is_writable,
            )?;
            require(
                token_program.key == &approved_program
                    && system.key == &solana_program::system_program::id(),
            )?;
            let mint_state = mint_state(mint, &approved_program)?;
            let decimals = mint_state.decimals;
            if initial_admin()?.is_some() {
                require(kind == AssetKind::Fungible)?;
                fixed_swap_amounts(cate_atoms, usdc_atoms, decimals)?;
            }
            if kind == AssetKind::Nft {
                validate_nft(&mint_state, usdc_atoms)?;
            }
            let now = Clock::get()?.unix_timestamp;
            require(id.iter().any(|b| *b != 0) && cate_genesis.iter().any(|b| *b != 0))?;
            require(
                cate_atoms > 0
                    && usdc_atoms > 0
                    && key_is_compressed(&maker_cate_claim_key)
                    && secret_hash.iter().any(|b| *b != 0),
            )?;
            require(
                expiry >= now.saturating_add(MIN_ACCEPT_WINDOW)
                    && expiry <= now.saturating_add(MAX_ORDER_LIFETIME),
            )?;
            require(
                usdc_refund_time >= expiry.saturating_add(MIN_REFUND_BUFFER)
                    && usdc_refund_time <= now.saturating_add(MAX_ORDER_LIFETIME),
            )?;
            checked_token(maker_token, mint.key, maker.key, &approved_program)?;
            let (order_key, order_bump) =
                Pubkey::find_program_address(&[ORDER_SEED, maker.key.as_ref(), &id], program_id);
            require(order_account.key == &order_key)?;
            let (vault_key, vault_bump) =
                Pubkey::find_program_address(&[VAULT_SEED, order_account.key.as_ref()], program_id);
            require(vault.key == &vault_key)?;
            let (authority, _) =
                Pubkey::find_program_address(&[AUTH_SEED, order_account.key.as_ref()], program_id);
            let rent = Rent::get()?;
            invoke_signed(
                &system_instruction::create_account(
                    maker.key,
                    order_account.key,
                    rent.minimum_balance(ORDER_SPACE),
                    ORDER_SPACE as u64,
                    program_id,
                ),
                &[maker.clone(), order_account.clone(), system.clone()],
                &[&[ORDER_SEED, maker.key.as_ref(), &id, &[order_bump]]],
            )?;
            invoke_signed(
                &system_instruction::create_account(
                    maker.key,
                    vault.key,
                    rent.minimum_balance(TokenAccount::LEN),
                    TokenAccount::LEN as u64,
                    token_program.key,
                ),
                &[maker.clone(), vault.clone(), system.clone()],
                &[&[VAULT_SEED, order_account.key.as_ref(), &[vault_bump]]],
            )?;
            invoke(
                &for_token_program(
                    token_instruction::initialize_account3(
                        &spl_token::id(),
                        vault.key,
                        mint.key,
                        &authority,
                    )?,
                    *token_program.key,
                ),
                &[vault.clone(), mint.clone(), token_program.clone()],
            )?;
            invoke(
                &for_token_program(
                    token_instruction::transfer_checked(
                        &spl_token::id(),
                        maker_token.key,
                        mint.key,
                        vault.key,
                        maker.key,
                        &[],
                        usdc_atoms,
                        decimals,
                    )?,
                    *token_program.key,
                ),
                &[
                    maker_token.clone(),
                    mint.clone(),
                    vault.clone(),
                    maker.clone(),
                    token_program.clone(),
                ],
            )?;
            require(
                checked_token(vault, mint.key, &authority, &approved_program)?.amount == usdc_atoms,
            )?;
            save_order(
                order_account,
                &Order {
                    version: 1,
                    status: Status::Open,
                    id,
                    maker: *maker.key,
                    mint: *mint.key,
                    vault: *vault.key,
                    cate_genesis,
                    cate_atoms,
                    usdc_atoms,
                    maker_cate_claim_key,
                    secret_hash,
                    expiry,
                    usdc_refund_time,
                    taker: Pubkey::default(),
                    taker_usdc_account: Pubkey::default(),
                    cate_refund_key: [0; 33],
                    cate_refund_height: 0,
                },
            )
        }
        Instruction::Accept {
            cate_refund_key,
            cate_refund_height,
        } => {
            // taker, order PDA, taker USDC token account
            let mut ai = accounts.iter();
            let taker = next_account_info(&mut ai)?;
            let order_account = next_account_info(&mut ai)?;
            let recipient = next_account_info(&mut ai)?;
            require(taker.is_signer && order_account.is_writable)?;
            let mut order = load_order(order_account, program_id)?;
            let (token_program, _) = asset_policy(program_id, &order.mint, ai.next(), true)?;
            if initial_admin()?.is_some() {
                // The mint precision was verified at post; protect open orders
                // created before a fixed-rate upgrade from being matched.
                require(order.cate_atoms > 0 && order.cate_atoms == order.usdc_atoms)?;
            }
            require(
                order.status == Status::Open
                    && Clock::get()?
                        .unix_timestamp
                        .saturating_add(MIN_ACCEPT_WINDOW)
                        <= order.expiry,
            )?;
            require(key_is_compressed(&cate_refund_key) && cate_refund_height > 0)?;
            checked_token(recipient, &order.mint, taker.key, &token_program)?;
            require(taker.key != &order.maker)?;
            order.status = Status::Matched;
            order.taker = *taker.key;
            order.taker_usdc_account = *recipient.key;
            order.cate_refund_key = cate_refund_key;
            order.cate_refund_height = cate_refund_height;
            save_order(order_account, &order)
        }
        Instruction::Cancel => settle(program_id, accounts, Settlement::Cancel),
        Instruction::Claim { secret } => settle(program_id, accounts, Settlement::Claim(secret)),
        Instruction::Refund => settle(program_id, accounts, Settlement::Refund),
        Instruction::RecoverSurplus => recover_surplus(program_id, accounts),
        Instruction::InitializeRegistry => initialize_registry(program_id, accounts),
        Instruction::ProposeAdmin { new_admin } => propose_admin(program_id, accounts, new_admin),
        Instruction::AcceptAdmin => accept_admin(program_id, accounts),
        Instruction::RegisterAsset { kind } => register_asset(program_id, accounts, kind),
        Instruction::SetAssetEnabled { enabled } => {
            set_asset_enabled(program_id, accounts, enabled)
        }
    }
}

#[derive(Clone, Copy)]
enum Settlement {
    Cancel,
    Claim([u8; 32]),
    Refund,
}

fn settle(program_id: &Pubkey, accounts: &[AccountInfo], action: Settlement) -> ProgramResult {
    // caller, order PDA, vault PDA, destination token, mint, authority PDA, token program, maker
    let mut ai = accounts.iter();
    let caller = next_account_info(&mut ai)?;
    let order_account = next_account_info(&mut ai)?;
    let vault = next_account_info(&mut ai)?;
    let destination = next_account_info(&mut ai)?;
    let mint = next_account_info(&mut ai)?;
    let authority_account = next_account_info(&mut ai)?;
    let token_program = next_account_info(&mut ai)?;
    let maker = next_account_info(&mut ai)?;
    let asset_account = ai.next();
    require(
        order_account.is_writable
            && vault.is_writable
            && destination.is_writable
            && maker.is_writable,
    )?;
    let (approved_program, _) = asset_policy(program_id, mint.key, asset_account, false)?;
    require(token_program.key == &approved_program)?;
    let mut order = load_order(order_account, program_id)?;
    require(maker.key == &order.maker && vault.key == &order.vault && mint.key == &order.mint)?;
    let decimals = mint_state(mint, &approved_program)?.decimals;
    let (authority, bump) =
        Pubkey::find_program_address(&[AUTH_SEED, order_account.key.as_ref()], program_id);
    require(authority_account.key == &authority)?;
    let vault_state = checked_token(vault, mint.key, &authority, &approved_program)?;
    // A third party may transfer more tokens into any token account. Surplus
    // must not be able to prevent the exact escrowed amount from settling.
    require(vault_state.amount >= order.usdc_atoms)?;
    let destination_before = checked_token(
        destination,
        mint.key,
        if matches!(action, Settlement::Claim(_)) {
            &order.taker
        } else {
            maker.key
        },
        &approved_program,
    )?
    .amount;
    let now = Clock::get()?.unix_timestamp;
    match action {
        Settlement::Cancel => {
            require(caller.is_signer && caller.key == maker.key && order.status == Status::Open)?;
            checked_token(destination, mint.key, maker.key, &approved_program)?;
            order.status = Status::Cancelled;
        }
        Settlement::Claim(secret) => {
            require(order.status == Status::Matched && now < order.usdc_refund_time)?;
            require(Sha256::digest(secret).as_slice() == order.secret_hash)?;
            require(destination.key == &order.taker_usdc_account)?;
            checked_token(destination, mint.key, &order.taker, &approved_program)?;
            order.status = Status::Claimed;
        }
        Settlement::Refund => {
            require(
                caller.is_signer
                    && caller.key == maker.key
                    && order.status == Status::Matched
                    && now >= order.usdc_refund_time,
            )?;
            checked_token(destination, mint.key, maker.key, &approved_program)?;
            order.status = Status::Refunded;
        }
    }
    let signer: &[&[u8]] = &[AUTH_SEED, order_account.key.as_ref(), &[bump]];
    invoke_signed(
        &for_token_program(
            token_instruction::transfer_checked(
                &spl_token::id(),
                vault.key,
                mint.key,
                destination.key,
                &authority,
                &[],
                order.usdc_atoms,
                decimals,
            )?,
            *token_program.key,
        ),
        &[
            vault.clone(),
            mint.clone(),
            destination.clone(),
            authority_account.clone(),
            token_program.clone(),
        ],
        &[signer],
    )?;
    require(
        checked_token(
            destination,
            mint.key,
            if matches!(action, Settlement::Claim(_)) {
                &order.taker
            } else {
                maker.key
            },
            &approved_program,
        )?
        .amount
            == destination_before
                .checked_add(order.usdc_atoms)
                .ok_or(ProgramError::ArithmeticOverflow)?,
    )?;
    if vault_state.amount == order.usdc_atoms {
        invoke_signed(
            &for_token_program(
                token_instruction::close_account(
                    &spl_token::id(),
                    vault.key,
                    maker.key,
                    &authority,
                    &[],
                )?,
                *token_program.key,
            ),
            &[
                vault.clone(),
                maker.clone(),
                authority_account.clone(),
                token_program.clone(),
            ],
            &[signer],
        )?;
    }
    save_order(order_account, &order)
}

fn recover_surplus(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    // maker, order PDA, vault PDA, maker token, mint, authority PDA, token program
    let mut ai = accounts.iter();
    let maker = next_account_info(&mut ai)?;
    let order_account = next_account_info(&mut ai)?;
    let vault = next_account_info(&mut ai)?;
    let destination = next_account_info(&mut ai)?;
    let mint = next_account_info(&mut ai)?;
    let authority_account = next_account_info(&mut ai)?;
    let token_program = next_account_info(&mut ai)?;
    let asset_account = ai.next();
    let order = load_order(order_account, program_id)?;
    require(maker.is_signer && maker.is_writable && maker.key == &order.maker)?;
    require(vault.is_writable && destination.is_writable && vault.key == &order.vault)?;
    let (approved_program, _) = asset_policy(program_id, mint.key, asset_account, false)?;
    require(mint.key == &order.mint && token_program.key == &approved_program)?;
    require(matches!(
        order.status,
        Status::Claimed | Status::Cancelled | Status::Refunded
    ))?;
    let decimals = mint_state(mint, &approved_program)?.decimals;
    let (authority, bump) =
        Pubkey::find_program_address(&[AUTH_SEED, order_account.key.as_ref()], program_id);
    require(authority_account.key == &authority)?;
    let amount = checked_token(vault, mint.key, &authority, &approved_program)?.amount;
    checked_token(destination, mint.key, maker.key, &approved_program)?;
    let signer: &[&[u8]] = &[AUTH_SEED, order_account.key.as_ref(), &[bump]];
    if amount > 0 {
        invoke_signed(
            &for_token_program(
                token_instruction::transfer_checked(
                    &spl_token::id(),
                    vault.key,
                    mint.key,
                    destination.key,
                    &authority,
                    &[],
                    amount,
                    decimals,
                )?,
                *token_program.key,
            ),
            &[
                vault.clone(),
                mint.clone(),
                destination.clone(),
                authority_account.clone(),
                token_program.clone(),
            ],
            &[signer],
        )?;
    }
    invoke_signed(
        &for_token_program(
            token_instruction::close_account(
                &spl_token::id(),
                vault.key,
                maker.key,
                &authority,
                &[],
            )?,
            *token_program.key,
        ),
        &[
            vault.clone(),
            maker.clone(),
            authority_account.clone(),
            token_program.clone(),
        ],
        &[signer],
    )
}
