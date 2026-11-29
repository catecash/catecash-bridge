#!/usr/bin/env node
// Public network checks and an explicit entry point for the funded escrow cases.
// This file never reads key material; the funded Rust client reads its local keypair.

import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { execFileSync, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, resolve } from 'node:path';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const tokenProgram = 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA';
const token2022Program = 'TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb';
const loader = 'BPFLoaderUpgradeab1e11111111111111111111111';
const alphabet = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';
const endpoints = {
  'solana-devnet': 'https://api.devnet.solana.com',
  'solana-testnet': 'https://api.testnet.solana.com',
  'solana-mainnet': 'https://api.mainnet-beta.solana.com',
};

function base58(bytes) {
  let number = BigInt('0x' + Buffer.from(bytes).toString('hex'));
  let encoded = '';
  while (number > 0n) {
    encoded = alphabet[Number(number % 58n)] + encoded;
    number /= 58n;
  }
  for (const byte of bytes) {
    if (byte !== 0) break;
    encoded = '1' + encoded;
  }
  return encoded || '1';
}

function option(args, name) {
  const at = args.indexOf(name);
  return at < 0 ? undefined : args[at + 1];
}

function check(ok, label, detail = '') {
  console.log((ok ? 'PASS ' : 'FAIL ') + label + (detail ? ': ' + detail : ''));
  if (!ok) throw new Error(label + (detail ? ': ' + detail : ''));
}

async function load(name) {
  if (!['devnet', 'devnet-token2022', 'devnet-multi-usdc', 'devnet-catecoin-twin', 'testnet', 'mainnet'].includes(name)) throw new Error('unknown network profile');
  const path = resolve(root, 'profiles', name + '.json');
  const profile = JSON.parse(await readFile(path, 'utf8'));
  check(profile.rpc === endpoints[profile.network], 'pinned RPC profile', profile.network);
  return { profile, path };
}

async function rpc(profile, method, params = []) {
  for (let attempt = 0; attempt < 3; attempt++) {
    const response = await fetch(profile.rpc, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
      signal: AbortSignal.timeout(15000),
    });
    if (response.status === 429 && attempt < 2) {
      await new Promise(resolveWait => setTimeout(resolveWait, 500 * (attempt + 1)));
      continue;
    }
    if (!response.ok) throw new Error(method + ' HTTP ' + response.status);
    const body = await response.json();
    if (body.error) throw new Error(method + ': ' + JSON.stringify(body.error));
    return body.result;
  }
  throw new Error(method + ' rate limited');
}

async function account(profile, address, encoding) {
  const result = await rpc(profile, 'getAccountInfo', [
    address, { encoding, commitment: 'finalized' },
  ]);
  return result.value;
}

async function preflight(profile, wallet, source) {
  const genesis = await rpc(profile, 'getGenesisHash');
  check(genesis === profile.solana_genesis, 'cluster genesis', genesis);

  const asset = profile.asset_label || 'SPL token';
  const assetProgram = profile.token_program || tokenProgram;
  check([tokenProgram, token2022Program].includes(assetProgram), 'supported token program');
  if (profile.network === 'solana-testnet') {
    check(asset.startsWith('mock USDC'), 'Testnet asset must be labeled mock USDC');
  }
  const mint = await account(profile, profile.mint, 'jsonParsed');
  if (!mint && !profile.funded_tests_enabled) {
    console.log('PENDING ' + asset + ' mint deployment: ' + profile.mint);
  } else {
    check(!!mint, asset + ' mint exists');
    check(mint.owner === assetProgram, 'SPL Token mint owner', mint.owner);
    check(mint.data?.parsed?.type === 'mint', 'mint account type');
    check(mint.data.parsed.info.decimals === 6, asset + ' has six decimals');
  }

  let programReady = false;
  if (!profile.program || !profile.program_data || !profile.program_sha256 || !profile.upgrade_authority) {
    console.log('PENDING program ID, data hash, and authority for ' + profile.network);
  } else {
    const program = await account(profile, profile.program, 'base64');
    check(!!program && program.executable, 'program executable', profile.program);
    check(program.owner === loader, 'upgradeable loader owner');
    const programBytes = Buffer.from(program.data[0], 'base64');
    check(programBytes.readUInt32LE(0) === 2, 'program account layout');
    check(base58(programBytes.subarray(4, 36)) === profile.program_data, 'program data address');
    const data = await account(profile, profile.program_data, 'base64');
    check(!!data && data.owner === loader, 'program data owner');
    const dataBytes = Buffer.from(data.data[0], 'base64');
    check(dataBytes.readUInt32LE(0) === 3 && dataBytes[12] === 1, 'program data layout');
    check(base58(dataBytes.subarray(13, 45)) === profile.upgrade_authority, 'upgrade authority');
    const hash = createHash('sha256').update(dataBytes.subarray(45)).digest('hex');
    check(hash === profile.program_sha256, 'deployed bytecode SHA-256', hash);
    programReady = true;
  }

  if (wallet) {
    const balance = await rpc(profile, 'getBalance', [
      wallet, { commitment: 'finalized' },
    ]);
    console.log('INFO wallet SOL: ' + Number(balance.value) / 1e9);
    if (mint) {
      const accounts = await rpc(profile, 'getTokenAccountsByOwner', [
        wallet, { mint: profile.mint }, { encoding: 'jsonParsed', commitment: 'finalized' },
      ]);
      const total = accounts.value.reduce((sum, entry) =>
        sum + BigInt(entry.account.data.parsed.info.tokenAmount.amount), 0n);
      console.log('INFO wallet ' + asset + ' base units: ' + total.toString());
    }
  }
  if (source) {
    check(!!wallet, 'wallet is required to validate a source token account');
    const token = await account(profile, source, 'jsonParsed');
    check(!!token && token.owner === assetProgram, 'source token program');
    check(token.data?.parsed?.info?.owner === wallet, 'source token owner');
    check(token.data?.parsed?.info?.mint === profile.mint, 'source ' + asset + ' mint');
  }
  return programReady;
}

async function recordTestnetDeployment(profile, path, binaryPath) {
  check(profile.network === 'solana-testnet', 'record deployment is Testnet only');
  check(!!binaryPath, 'built SBF binary path is required');
  const genesis = await rpc(profile, 'getGenesisHash');
  check(genesis === profile.solana_genesis, 'cluster genesis', genesis);
  const mint = await account(profile, profile.mint, 'jsonParsed');
  check(!!mint && mint.owner === tokenProgram && mint.data?.parsed?.type === 'mint' &&
    mint.data.parsed.info.decimals === 6, 'mock mint is a six-decimal legacy SPL token');
  check(mint.data.parsed.info.mintAuthority === profile.upgrade_authority,
    'mock mint authority is the Testnet fee payer');
  const program = await account(profile, profile.program, 'base64');
  check(!!program && program.executable && program.owner === loader, 'Testnet program executable');
  const programBytes = Buffer.from(program.data[0], 'base64');
  check(programBytes.readUInt32LE(0) === 2, 'program account layout');
  const programData = base58(programBytes.subarray(4, 36));
  const data = await account(profile, programData, 'base64');
  check(!!data && data.owner === loader, 'program data owner');
  const dataBytes = Buffer.from(data.data[0], 'base64');
  check(dataBytes.readUInt32LE(0) === 3 && dataBytes[12] === 1, 'program data layout');
  check(base58(dataBytes.subarray(13, 45)) === profile.upgrade_authority,
    'Testnet upgrade authority');
  const deployedHash = createHash('sha256').update(dataBytes.subarray(45)).digest('hex');
  const builtHash = createHash('sha256').update(await readFile(binaryPath)).digest('hex');
  check(deployedHash === builtHash, 'deployed bytecode matches mock-mint build', deployedHash);
  const updated = { ...profile, program_data: programData, program_sha256: deployedHash,
    funded_tests_enabled: true };
  await writeFile(path, JSON.stringify(updated, null, 2) + '\n');
  console.log('PASS recorded Testnet mock-token deployment in ' + path);
}

async function recordDevnetToken2022Deployment(profile, path, binaryPath) {
  check(profile.network === 'solana-devnet' && profile.token_program === token2022Program,
    'record deployment is for the Devnet Token-2022 profile only');
  check(!!binaryPath, 'built SBF binary path is required');
  check(await rpc(profile, 'getGenesisHash') === profile.solana_genesis, 'cluster genesis');
  const mint = await account(profile, profile.mint, 'jsonParsed');
  check(!!mint && mint.owner === token2022Program && mint.data?.parsed?.type === 'mint' &&
    mint.data.parsed.info.decimals === 6, 'disposable six-decimal Token-2022 mint');
  const program = await account(profile, profile.program, 'base64');
  check(!!program && program.executable && program.owner === loader, 'new Devnet program executable');
  const programBytes = Buffer.from(program.data[0], 'base64');
  check(programBytes.readUInt32LE(0) === 2, 'program account layout');
  const programData = base58(programBytes.subarray(4, 36));
  const data = await account(profile, programData, 'base64');
  check(!!data && data.owner === loader, 'program data owner');
  const dataBytes = Buffer.from(data.data[0], 'base64');
  check(dataBytes.readUInt32LE(0) === 3 && dataBytes[12] === 1, 'program data layout');
  check(base58(dataBytes.subarray(13, 45)) === profile.upgrade_authority, 'upgrade authority');
  const deployedHash = createHash('sha256').update(dataBytes.subarray(45)).digest('hex');
  const binary = await readFile(binaryPath);
  const builtHash = createHash('sha256').update(binary).digest('hex');
  check(builtHash === profile.program_sha256, 'binary matches candidate hash', builtHash);
  check(dataBytes.subarray(45, 45 + binary.length).equals(binary) &&
    dataBytes.subarray(45 + binary.length).every(byte => byte === 0),
  'deployed bytecode matches candidate build (including loader padding)', deployedHash);
  await writeFile(path, JSON.stringify({ ...profile, program_data: programData,
    program_sha256: deployedHash, funded_tests_enabled: true }, null, 2) + '\n');
  console.log('PASS recorded Devnet token-only deployment');
}

async function recordMainnetDeployment(profile, path, binaryPath) {
  check(profile.network === 'solana-mainnet' && profile.token_program === token2022Program,
    'record deployment is for the pinned Mainnet Token-2022 profile only');
  check(!!binaryPath, 'built SBF binary path is required');
  check(await rpc(profile, 'getGenesisHash') === profile.solana_genesis, 'Mainnet genesis');
  const mint = await account(profile, profile.mint, 'jsonParsed');
  check(!!mint && mint.owner === token2022Program && mint.data?.parsed?.type === 'mint' &&
    mint.data.parsed.info.decimals === 6 &&
    mint.data.parsed.info.mintAuthority === null &&
    mint.data.parsed.info.freezeAuthority === null,
  'pinned six-decimal Catecoin mint without mint or freeze authority');
  const program = await account(profile, profile.program, 'base64');
  check(!!program && program.executable && program.owner === loader, 'Mainnet program executable');
  const programBytes = Buffer.from(program.data[0], 'base64');
  check(programBytes.readUInt32LE(0) === 2, 'program account layout');
  const programData = base58(programBytes.subarray(4, 36));
  const data = await account(profile, programData, 'base64');
  check(!!data && data.owner === loader, 'program data owner');
  const dataBytes = Buffer.from(data.data[0], 'base64');
  check(dataBytes.readUInt32LE(0) === 3 && dataBytes[12] === 1, 'program data layout');
  check(base58(dataBytes.subarray(13, 45)) === profile.upgrade_authority, 'upgrade authority');
  const binary = await readFile(binaryPath);
  const builtHash = createHash('sha256').update(binary).digest('hex');
  check(builtHash === profile.candidate_sha256, 'binary matches frozen Mainnet candidate', builtHash);
  check(dataBytes.subarray(45, 45 + binary.length).equals(binary) &&
    dataBytes.subarray(45 + binary.length).every(byte => byte === 0),
  'deployed bytecode matches candidate build (including loader padding)');
  const deployedHash = createHash('sha256').update(dataBytes.subarray(45)).digest('hex');
  await writeFile(path, JSON.stringify({ ...profile, program_data: programData,
    program_sha256: deployedHash, funded_tests_enabled: false }, null, 2) + '\n');
  console.log('PASS recorded pinned Mainnet deployment');
}

function listCases(profile) {
  const cases = [
    ['cluster genesis', 'read-only'],
    [(profile.asset_label || 'SPL token') + ' mint owner and decimals', 'read-only'],
    ['program, authority, and bytecode hash', 'read-only'],
    ['source token account owner and mint', 'read-only'],
    ['exact funded post and recorded deadline', 'claim/refund/cancel'],
    ['second-wallet acceptance and fixed recipient', 'claim/refund'],
    ['foreign-owned recipient rejected', 'claim/refund/cancel'],
    ['duplicate accept, matched cancel, wrong secret, diversion, early refund rejected', 'claim/refund'],
    ['exact secret claim and closed vault', 'claim'],
    ['wrong caller, diverted cancel, pre-accept claim rejected', 'cancel'],
    ['restart, exact cancel, reused ID rejected', 'cancel'],
    ['timed exact refund and closed vault', 'refund after deadline'],
  ];
  for (const [name, mode] of cases) {
    console.log(mode.padEnd(23) + name);
  }
  console.log('Funded cases enabled: ' + (profile.funded_tests_enabled ? 'yes' : 'no'));
}

async function main() {
  const [command, name, mode, ...rest] = process.argv.slice(2);
  if (!command || !name) {
    throw new Error('usage: network-suite.mjs <preflight|cases|funded|record-devnet-token2022> <devnet|devnet-token2022|devnet-multi-usdc|testnet|mainnet> [mode] [options]');
  }
  const { profile, path } = await load(name);
  if (command === 'cases') {
    listCases(profile);
    return;
  }
  if (command === 'record-testnet') {
    await recordTestnetDeployment(profile, path, option(process.argv.slice(4), '--binary'));
    return;
  }
  if (command === 'record-devnet-token2022') {
    await recordDevnetToken2022Deployment(profile, path, option(process.argv.slice(4), '--binary'));
    return;
  }
  if (command === 'record-mainnet') {
    await recordMainnetDeployment(profile, path, option(process.argv.slice(4), '--binary'));
    return;
  }
  if (command === 'preflight') {
    const args = process.argv.slice(4);
    await preflight(profile, option(args, '--wallet'), option(args, '--source'));
    return;
  }
  if (command !== 'funded' || !['claim', 'refund', 'cancel'].includes(mode)) {
    throw new Error('funded mode must be claim, refund, or cancel');
  }
  if (!profile.funded_tests_enabled) throw new Error('funded cases disabled in this profile');
  if (!profile.program || !profile.cate_genesis) throw new Error('reviewed program and CATE genesis required');
  const maker = option(rest, '--maker');
  const taker = option(rest, '--taker');
  const source = option(rest, '--source');
  const record = option(rest, '--record');
  if (!maker || !source || !record) throw new Error('funded case needs --maker, --source, and --record');
  if (profile.network === 'solana-mainnet' && option(rest, '--ack-mainnet') !== profile.program) {
    throw new Error('mainnet funded case requires --ack-mainnet matching the program ID');
  }
  const wallet = execFileSync('solana-keygen', ['pubkey', maker], { encoding: 'utf8' }).trim();
  const ready = await preflight(profile, wallet, source);
  if (!ready) throw new Error('funded test blocked: program preflight incomplete');
  const child = spawnSync('cargo', [
    '+1.99.0', 'run', '--locked', '--quiet', '--example', 'devnet_roundtrip', '--',
    mode, maker, profile.program, source, record, '--profile', path,
  ], {
    cwd: root,
    stdio: 'inherit',
    env: {
      ...process.env,
      CATE_USDC_MINT: profile.mint,
      ...(taker ? { CATE_TEST_TAKER_KEYPAIR: taker } : {}),
      ...(profile.allowed_mints ? { CATE_ALLOWED_MINTS: profile.allowed_mints } : {}),
      ...(profile.network === 'solana-mainnet' ? { CATE_MAINNET_LIVE_TEST_PROGRAM: profile.program } : {}),
    },
  });
  if (child.status !== 0) throw new Error('funded case exited with status ' + child.status);
}

main().catch(error => {
  console.error('FAIL ' + error.message);
  process.exitCode = 1;
});
