//! Devnet-only registry administration for the separate multi-asset program.
//! Keypair paths must refer to owner-only files outside this repository.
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

const DEVNET: &str = "https://api.devnet.solana.com";
const GENESIS: &str = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";
const TOKEN_2022: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn ix(program: Pubkey, data: OrderInstruction, accounts: Vec<AccountMeta>) -> Result<Instruction> {
    Ok(Instruction {
        program_id: program,
        data: borsh::to_vec(&data)?,
        accounts,
    })
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 4 {
        return Err("usage: admin_assets <keypair-outside-repo> <program-id> <init|register|enable|disable|propose|accept|show> [mint] [legacy|token2022|fungible|nft|new-admin]".into());
    }
    let rpc = RpcClient::new_with_commitment(DEVNET.to_string(), CommitmentConfig::confirmed());
    if rpc.get_genesis_hash()?.to_string() != GENESIS {
        return Err("Devnet genesis mismatch".into());
    }
    let signer = read_keypair_file(&args[1]).map_err(|e| format!("keypair: {e}"))?;
    let program = Pubkey::from_str(&args[2])?;
    let registry = Pubkey::find_program_address(&[b"registry"], &program).0;
    let action = args[3].as_str();
    if action == "show" {
        let state = Registry::try_from_slice(&rpc.get_account_data(&registry)?)?;
        println!(
            "registry={registry} admin={} pending={}",
            state.admin, state.pending_admin
        );
        if let Some(mint_text) = args.get(4) {
            let mint = Pubkey::from_str(mint_text)?;
            let asset = Pubkey::find_program_address(&[b"asset", mint.as_ref()], &program).0;
            let state = Asset::try_from_slice(&rpc.get_account_data(&asset)?)?;
            println!(
                "asset={asset} mint={} program={} kind={:?} enabled={}",
                state.mint, state.token_program, state.kind, state.enabled
            );
        }
        return Ok(());
    }
    let admin = signer.pubkey();
    let instruction = match action {
        "init" => ix(
            program,
            OrderInstruction::InitializeRegistry,
            vec![
                AccountMeta::new(admin, true),
                AccountMeta::new(registry, false),
                AccountMeta::new_readonly(system_program::id(), false),
            ],
        )?,
        "accept" => ix(
            program,
            OrderInstruction::AcceptAdmin,
            vec![
                AccountMeta::new_readonly(admin, true),
                AccountMeta::new(registry, false),
            ],
        )?,
        "propose" => {
            let successor = Pubkey::from_str(args.get(4).ok_or("missing new admin")?)?;
            ix(
                program,
                OrderInstruction::ProposeAdmin {
                    new_admin: successor,
                },
                vec![
                    AccountMeta::new_readonly(admin, true),
                    AccountMeta::new(registry, false),
                ],
            )?
        }
        "register" | "enable" | "disable" => {
            let mint = Pubkey::from_str(args.get(4).ok_or("missing mint")?)?;
            let asset = Pubkey::find_program_address(&[b"asset", mint.as_ref()], &program).0;
            if action == "register" {
                let token_program = match args.get(5).map(String::as_str) {
                    Some("legacy") => spl_token::id(),
                    Some("token2022") => Pubkey::from_str(TOKEN_2022)?,
                    _ => return Err("register requires legacy or token2022".into()),
                };
                let kind = match args.get(6).map(String::as_str) {
                    Some("fungible") => AssetKind::Fungible,
                    Some("nft") => AssetKind::Nft,
                    _ => return Err("register requires fungible or nft".into()),
                };
                ix(
                    program,
                    OrderInstruction::RegisterAsset { kind },
                    vec![
                        AccountMeta::new(admin, true),
                        AccountMeta::new_readonly(registry, false),
                        AccountMeta::new(asset, false),
                        AccountMeta::new_readonly(mint, false),
                        AccountMeta::new_readonly(token_program, false),
                        AccountMeta::new_readonly(system_program::id(), false),
                    ],
                )?
            } else {
                ix(
                    program,
                    OrderInstruction::SetAssetEnabled {
                        enabled: action == "enable",
                    },
                    vec![
                        AccountMeta::new_readonly(admin, true),
                        AccountMeta::new_readonly(registry, false),
                        AccountMeta::new(asset, false),
                    ],
                )?
            }
        }
        _ => return Err("unknown action".into()),
    };
    let tx = Transaction::new_signed_with_payer(
        &[instruction],
        Some(&admin),
        &[&signer],
        rpc.get_latest_blockhash()?,
    );
    let signature = rpc.send_and_confirm_transaction(&tx)?;
    println!("{action} confirmed: {signature}");
    Ok(())
}
