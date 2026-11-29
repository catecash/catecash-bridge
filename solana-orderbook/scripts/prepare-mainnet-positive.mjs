#!/usr/bin/env node
// Prepare one 1 CATE / 100 Catecoin Mainnet order without broadcasting.
// The resulting record contains a claim preimage and signed CATE transactions.
import fs from 'node:fs';
import path from 'node:path';
import { createHash, randomBytes } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { addressAndWif } from '../../../catecash-chrome-wallet/src/cate-address.mjs';
import { publicKeyFromSecret } from '../../../catecash-chrome-wallet/src/cate-keylib.mjs';
import { spendableUtxos } from '../../../catecash-chrome-wallet/src/cate-gateway.js';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const proof = path.resolve(root, '../../catecash-zebra/target/debug/mainnet_proof');
const [recordPath, makerPath, takerPath] = process.argv.slice(2);
if (!recordPath || !makerPath || !takerPath || ![recordPath, makerPath, takerPath].every(path.isAbsolute)) {
  throw new Error('usage: prepare-mainnet-positive.mjs <absolute-owner-only-record> <absolute-maker-cate-key> <absolute-taker-cate-key>');
}
if (fs.existsSync(recordPath)) throw new Error('recovery record already exists');
const maker = JSON.parse(fs.readFileSync(makerPath, 'utf8'));
const taker = JSON.parse(fs.readFileSync(takerPath, 'utf8'));
if (maker.network !== 'CatecashMainnet' || taker.network !== 'CatecashMainnet' ||
    !/^[0-9a-f]{64}$/.test(maker.cateKey) || !/^[0-9a-f]{64}$/.test(taker.cateKey)) {
  throw new Error('invalid Catecash Mainnet test keys');
}
const makerSecret = Buffer.from(maker.cateKey, 'hex');
const takerSecret = Buffer.from(taker.cateKey, 'hex');
const makerAddress = (await addressAndWif(makerSecret, 'mainnet')).address;
const takerAddress = (await addressAndWif(takerSecret, 'mainnet')).address;
if (makerAddress !== 'CaYMq1mqeeAFgnbvCR6oUvDWXUk7FM4niu5' ||
    takerAddress !== 'CaCsY2udJBZ9AxRmypDmQeRNvP5uFgBRRxC') {
  throw new Error('Catecash address identity mismatch');
}
const makerPub = Buffer.from(publicKeyFromSecret(makerSecret)).toString('hex');
const takerPub = Buffer.from(publicKeyFromSecret(takerSecret)).toString('hex');
const utxos = await spendableUtxos('mainnet', takerAddress);
const coin = utxos.utxos.find(utxo => !utxo.coinbase && BigInt(utxo.value) >= 100_020_000n);
if (!coin || utxos.height - coin.height + 1 < 10) throw new Error('no confirmed ordinary CATE UTXO for 1 CATE lock and fees');
const orderId = randomBytes(32).toString('hex');
const secret = randomBytes(32).toString('hex');
const cateRefundHeight = utxos.height + 120;
const cateTxExpiryHeight = utxos.height + 5000;
const request = { network: 'catecash-mainnet',
  genesis_hex: '050bf7476db81684aeb38337fc931bd8bc4480fde43fb0a14fef172f85c5c323',
  secret_hex: taker.cateKey, maker_secret_hex: maker.cateKey, swap_secret_hex: secret,
  tip_height: utxos.height, refund_height: cateRefundHeight,
  tx_expiry_height: cateTxExpiryHeight, cate_atoms: 100_000_000, utxo: coin };
const prepared = spawnSync(proof, [], { input: JSON.stringify(request), encoding: 'utf8', maxBuffer: 1024 * 1024 });
makerSecret.fill(0);
takerSecret.fill(0);
if (prepared.status !== 0) throw new Error(`offline CATE proof failed: ${prepared.stderr.trim().slice(0, 300)}`);
const cate = JSON.parse(prepared.stdout);
const hash = createHash('sha256').update(Buffer.from(secret, 'hex')).digest('hex');
const redeemScript = Buffer.from(cate.redeem_script_hex, 'hex');
const scriptHash = createHash('ripemd160').update(createHash('sha256').update(redeemScript).digest()).digest();
const cateLockScriptHex = Buffer.concat([Buffer.from([0xa9, 0x14]), scriptHash, Buffer.from([0x87])]).toString('hex');
if (cate.network !== 'catecash-mainnet' || cate.genesis_hex !== request.genesis_hex ||
    cate.cate_atoms !== 100_000_000 || cate.secret_hash_hex !== hash ||
    cate.maker_cate_claim_key_hex !== makerPub || cate.taker_cate_refund_key_hex !== takerPub ||
    cate.refund_height !== cateRefundHeight || cate.tx_expiry_height !== cateTxExpiryHeight) {
  throw new Error('offline CATE proof terms mismatch');
}
const now = Math.floor(Date.now() / 1000);
const solanaExpiry = now + 3 * 60 * 60;
const solanaRefund = solanaExpiry + 6 * 60 * 60 + 15 * 60;
const record = {
  version: 1, purpose: 'controlled-mainnet-positive-swap', network: 'catecash-mainnet',
  cate_genesis_hex: request.genesis_hex, solana_program: '6AgT9VcmLgLESMxqAGXyt82U8FMf68YmgBLSf5azsbZH',
  solana_genesis: '5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d',
  mint: '4kShvfhLCUbNHbiG1PoYyi5e318jrUBtj3HSxqtRpump',
  maker_solana: '2UxeCco8B2DxhQDYEG3EG3b38MVZ4RYZNv4HMSjr2oEA',
  taker_solana: 'GJTGQEwH1Xnk3c8dFScoSYSi2QAzApo5ia1zHiTFPZWt',
  maker_token_account: '9Ggqo2RaKnLUcDbTGhdzXgGFKbNK4HeK6bYhVKVkS823',
  taker_token_account: 'CTnMyTxVnhkB7FvQzW7wZu3Trm7dqEyXwKwgRP4C8CbD',
  maker_cate_address: makerAddress, taker_cate_address: takerAddress,
  order_id_hex: orderId, swap_secret_hex: secret, secret_hash_hex: hash,
  maker_cate_claim_key_hex: makerPub, taker_cate_refund_key_hex: takerPub,
  cate_atoms: 100_000_000, token_atoms: 100_000_000,
  cate_tip_height: utxos.height, cate_refund_height: cateRefundHeight,
  cate_tx_expiry_height: cateTxExpiryHeight,
  cate_funding_input: { txid: coin.txid, index: coin.index, value: coin.value, height: coin.height },
  cate_funding_txid: cate.funding_txid, cate_funding_hex: cate.funding_hex,
  cate_claim_txid: cate.claim_txid, cate_claim_hex: cate.claim_hex,
  cate_refund_txid: cate.refund_txid, cate_refund_hex: cate.refund_hex,
  cate_redeem_script_hex: cate.redeem_script_hex, cate_lock_script_hex: cateLockScriptHex,
  solana_expiry: solanaExpiry, solana_refund_time: solanaRefund,
  cate_lock_confirmed: false, cate_claim_confirmed: false,
};
fs.mkdirSync(path.dirname(recordPath), { recursive: true, mode: 0o700 });
const fd = fs.openSync(recordPath, 'wx', 0o600);
try { fs.writeFileSync(fd, JSON.stringify(record, null, 2) + '\n'); fs.fsyncSync(fd); }
finally { fs.closeSync(fd); }
console.log(JSON.stringify({ record: recordPath, orderId, cateAmount: 1, tokenAmount: 100,
  cateTipHeight: utxos.height, cateRefundHeight, cateTxExpiryHeight,
  solanaExpiry, solanaRefund, cateFundingTxid: cate.funding_txid }));
