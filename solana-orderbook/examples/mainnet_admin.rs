//! Restricted Mainnet setup for the pinned Catecoin-only swap program.
//! The signer file must remain outside the repository.
use std::{env, error::Error, str::FromStr};

use borsh::BorshDeserialize;
use catecash_solana_orderbook::{Asset, AssetKind, Instruction as OrderInstruction, Registry};
use solana_client::rpc_client::RpcClient;
use solana_sdk::{
    commitment_config::CommitmentConfig,
    instruction::{AccountMeta, Instruction},
    pubkey::Pubkey,
    signature::{read_keypair_file, Signer},
    system_program,
    transaction::Transaction,
};

const RPC: &str = "https://api.mainnet-beta.solana.com";
const GENESIS: &str = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";
const PROGRAM: &str = "6AgT9VcmLgLESMxqAGXyt82U8FMf68YmgBLSf5azsbZH";
const ADMIN: &str = "2UxeCco8B2DxhQDYEG3EG3b38MVZ4RYZNv4HMSjr2oEA";
const MINT: &str = "4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump";
const TOKEN_2022: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.len() != 3 || !["init", "register", "enable", "disable", "show"].contains(&args[2].as_str()) {
        return Err("usage: mainnet_admin <owner-only-authority-keypair> <init|register|enable|disable|show>".into());
    }
    let rpc = RpcClient::new_with_commitment(RPC.to_string(), CommitmentConfig::finalized());
    if rpc.get_genesis_hash()?.to_string() != GENESIS {
        return Err("Mainnet genesis mismatch".into());
    }
    let signer = read_keypair_file(&args[1]).map_err(|e| format!("keypair: {e}"))?;
    if signer.pubkey().to_string() != ADMIN {
        return Err("authority key mismatch".into());
    }
    let program = Pubkey::from_str(PROGRAM)?;
    let mint = Pubkey::from_str(MINT)?;
    let registry = Pubkey::find_program_address(&[b"registry"], &program).0;
    let asset = Pubkey::find_program_address(&[b"asset", mint.as_ref()], &program).0;

    if args[2] == "show" {
        let registry_state = Registry::try_from_slice(&rpc.get_account_data(&registry)?)?;
        let asset_state = Asset::try_from_slice(&rpc.get_account_data(&asset)?)?;
        if registry_state.admin != signer.pubkey()
            || asset_state.mint != mint
            || asset_state.token_program != Pubkey::from_str(TOKEN_2022)?
            || asset_state.kind != AssetKind::Fungible
        {
            return Err("Mainnet registry or asset does not match the pinned configuration".into());
        }
        println!("registry={registry} admin={} asset={asset} mint={} enabled={}", registry_state.admin, asset_state.mint, asset_state.enabled);
        return Ok(());
    }

    if rpc.get_account(&program)?.executable != true {
        return Err("program is not executable".into());
    }
    let (data, accounts) = if args[2] == "init" {
        (
            OrderInstruction::InitializeRegistry,
            vec![
                AccountMeta::new(signer.pubkey(), true),
                AccountMeta::new(registry, false),
                AccountMeta::new_readonly(system_program::id(), false),
            ],
        )
    } else if args[2] == "register" {
        let token_program = Pubkey::from_str(TOKEN_2022)?;
        (
            OrderInstruction::RegisterAsset { kind: AssetKind::Fungible },
            vec![
                AccountMeta::new(signer.pubkey(), true),
                AccountMeta::new_readonly(registry, false),
                AccountMeta::new(asset, false),
                AccountMeta::new_readonly(mint, false),
                AccountMeta::new_readonly(token_program, false),
                AccountMeta::new_readonly(system_program::id(), false),
            ],
        )
    } else {
        (
            OrderInstruction::SetAssetEnabled { enabled: args[2] == "enable" },
            vec![
                AccountMeta::new_readonly(signer.pubkey(), true),
                AccountMeta::new_readonly(registry, false),
                AccountMeta::new(asset, false),
            ],
        )
    };
    let ix = Instruction { program_id: program, data: borsh::to_vec(&data)?, accounts };
    let tx = Transaction::new_signed_with_payer(
        &[ix],
        Some(&signer.pubkey()),
        &[&signer],
        rpc.get_latest_blockhash()?,
    );
    let signature = rpc.send_and_confirm_transaction(&tx)?;
    println!("{} confirmed: {signature}", args[2]);
    Ok(())
}
