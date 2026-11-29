#!/usr/bin/env python3
"""Run a tiny Catecash devnet HTLC claim/refund proof without changing Zebra.

The test key and RPC cookie are read from local files and never printed or
stored in the recovery record. The record contains signed test transactions,
including the claim preimage, so it is restricted to the current user.
"""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from urllib.request import Request, urlopen

EXPECTED_GENESIS = "6b9c4d783359202111571c123309b2c0511d1bf9036f74dee4921f04e1f0a9cf"
ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def decode_wif(wif):
    number = 0
    for letter in wif:
        number = number * 58 + ALPHABET.index(letter)
    raw = number.to_bytes((number.bit_length() + 7) // 8, "big")
    raw = b"\x00" * (len(wif) - len(wif.lstrip("1"))) + raw
    payload, checksum = raw[:-4], raw[-4:]
    assert hashlib.sha256(hashlib.sha256(payload).digest()).digest()[:4] == checksum
    assert len(payload) == 34 and payload[0] == 0xF0 and payload[-1] == 1
    return payload[1:33].hex()


def rpc(cookie_path, method, params):
    credential = cookie_path.read_text().strip().encode()
    auth = base64.b64encode(credential).decode()
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    request = Request("http://127.0.0.1:34342/", body,
                      {"Content-Type": "application/json", "Authorization": "Basic " + auth})
    with urlopen(request, timeout=15) as response:
        reply = json.load(response)
    if reply.get("error"):
        raise RuntimeError(f"{method}: {reply['error']}")
    return reply["result"]


def save_record(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary = tempfile.mkstemp(prefix=".cate-htlc-", dir=path.parent)
    try:
        with os.fdopen(fd, "w") as file:
            os.fchmod(file.fileno(), 0o600)
            json.dump(data, file)
            file.write("\n")
            file.flush()
            os.fsync(file.fileno())
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def confirmations(cookie_path, txid):
    try:
        entry = rpc(cookie_path, "getrawtransaction", [txid, 1])
    except RuntimeError:
        return None
    return entry.get("confirmations", 0) if isinstance(entry, dict) else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=["identity", "prepare", "fund", "settle", "status", "state", "verify", "secret"])
    parser.add_argument("--cookie-file", type=Path, required=True)
    parser.add_argument("--key-file", type=Path)
    parser.add_argument("--maker-key-file", type=Path)
    parser.add_argument("--record", type=Path, default=Path("/private/tmp/cate-htlc-devnet-proof.json"))
    parser.add_argument("--terms-stdin", action="store_true",
                        help="read accepted Solana order terms from stdin for a bound test")
    args = parser.parse_args()

    chain = rpc(args.cookie_file, "getblockchaininfo", [])
    assert chain["chain"] == "catecash-devnet"
    assert rpc(args.cookie_file, "getblockhash", [0]) == EXPECTED_GENESIS

    builder = Path(__file__).resolve().parents[3] / "catecash-zebra/target/debug/devnet_proof"
    if args.phase == "identity":
        if args.key_file is None or args.maker_key_file is None:
            parser.error("identity requires --key-file and --maker-key-file")
        key = json.loads(args.key_file.read_text())
        maker_key = json.loads(args.maker_key_file.read_text())
        assert key["network"] == "CatecashDevnet"
        assert maker_key["network"] == "CatecashDevnet"
        request = {"action": "identity", "secret_hex": decode_wif(key["private_key_wif"]),
                   "maker_secret_hex": maker_key["secret_hex"]}
        result = subprocess.run([str(builder)], input=json.dumps(request), text=True,
                                capture_output=True, check=True)
        identity = json.loads(result.stdout)
        print(json.dumps({"network": chain["chain"], "genesis_hex": EXPECTED_GENESIS,
                          "tip_height": chain["blocks"], **identity}))
        return

    if args.phase == "prepare":
        if args.key_file is None or args.maker_key_file is None:
            parser.error("prepare requires --key-file and --maker-key-file")
        terms = json.load(sys.stdin) if args.terms_stdin else None
        if terms is not None:
            assert not args.record.exists(), "bound recovery record already exists"
            assert terms["network"] == chain["chain"]
            assert terms["cate_genesis_hex"] == EXPECTED_GENESIS
            assert len(terms["swaps"]) == 2
            assert all(swap["refund_height"] >= chain["blocks"] + 2 for swap in terms["swaps"])
        key = json.loads(args.key_file.read_text())
        maker_key = json.loads(args.maker_key_file.read_text())
        assert key["network"] == "CatecashDevnet"
        assert maker_key["network"] == "CatecashDevnet"
        utxos = rpc(args.cookie_file, "getaddressutxos", [{"addresses": [key["address"]]}])
        ordinary = []
        for coin in sorted(utxos, key=lambda item: item["height"], reverse=True)[:50]:
            if chain["blocks"] - coin["height"] + 1 < 10:
                continue
            if coin["satoshis"] <= 1_010_000:
                continue
            previous = rpc(args.cookie_file, "getrawtransaction", [coin["txid"], 1])
            if any("coinbase" in vin for vin in previous.get("vin", [])):
                continue
            ordinary.append(coin)
            if len(ordinary) == 2:
                break
        if len(ordinary) < 2:
            raise RuntimeError("two confirmed non-coinbase test UTXOs are required; "
                               "coinbase rewards must be shielded before transparent use")
        request = {"secret_hex": decode_wif(key["private_key_wif"]),
                   "maker_secret_hex": maker_key["secret_hex"],
                   "tip_height": chain["blocks"],
                   "utxos": [{"txid": coin["txid"], "index": coin["outputIndex"],
                              "value": coin["satoshis"], "script_hex": coin["script"]}
                             for coin in ordinary]}
        if terms is not None:
            request["swaps"] = terms["swaps"]
        result = subprocess.run([str(builder)], input=json.dumps(request), text=True,
                                capture_output=True, check=True)
        record = json.loads(result.stdout)
        if terms is not None:
            for expected, actual in zip(terms["swaps"], record["swaps"]):
                for field_name in ("path", "refund_height", "secret_hash_hex",
                                   "maker_cate_claim_key_hex", "taker_cate_refund_key_hex",
                                   "cate_atoms"):
                    assert expected[field_name] == actual[field_name], field_name
            record["solana_binding"] = terms["solana_binding"]
        record["funding_submitted"] = []
        record["spends_submitted"] = []
        save_record(args.record, record)
        print(f"Prepared two signed test swaps; recovery record: {args.record}")
        return

    record = json.loads(args.record.read_text())
    assert record["network"] == "catecash-devnet"
    if args.phase == "state":
        print(json.dumps({"height": chain["blocks"], "swaps": [
            {"path": swap["path"], "funding_txid": swap["funding_txid"],
             "funding_confirmations": confirmations(args.cookie_file, swap["funding_txid"]) or 0,
             "spend_txid": swap["spend_txid"],
             "spend_confirmations": confirmations(args.cookie_file, swap["spend_txid"]) or 0,
             "refund_height": swap["refund_height"]}
            for swap in record["swaps"]]}))
        return
    if args.phase == "verify":
        for swap in record["swaps"]:
            assert (confirmations(args.cookie_file, swap["funding_txid"]) or 0) >= 1
            transaction = rpc(args.cookie_file, "getrawtransaction", [swap["funding_txid"], 1])
            redeem = bytes.fromhex(swap["redeem_script_hex"])
            script = "a914" + hashlib.new("ripemd160", hashlib.sha256(redeem).digest()).hexdigest() + "87"
            output = transaction["vout"][0]
            assert output["valueZat"] == swap["cate_atoms"]
            assert output["scriptPubKey"]["hex"] == script
        print(json.dumps({"verified": True, "funding_txids": [swap["funding_txid"] for swap in record["swaps"]]}))
        return
    if args.phase == "secret":
        swap = next(item for item in record["swaps"] if item["path"] == "claim")
        assert (confirmations(args.cookie_file, swap["spend_txid"]) or 0) >= 1
        transaction = rpc(args.cookie_file, "getrawtransaction", [swap["spend_txid"], 1])
        tokens = transaction["vin"][0]["scriptSig"]["asm"].split()
        assert len(tokens) == 4 and len(tokens[1]) == 64
        assert hashlib.sha256(bytes.fromhex(tokens[1])).hexdigest() == swap["secret_hash_hex"]
        print(json.dumps({"secret_hex": tokens[1], "claim_txid": swap["spend_txid"]}))
        return
    if args.phase == "fund":
        for swap in record["swaps"]:
            if swap["funding_txid"] in record["funding_submitted"]:
                continue
            txid = swap["funding_txid"]
            if confirmations(args.cookie_file, txid) is None:
                broadcast = rpc(args.cookie_file, "sendrawtransaction", [swap["funding_hex"]])
                assert str(broadcast) == txid
            record["funding_submitted"].append(txid)
            save_record(args.record, record)
            print(f"Recorded {swap['path']} funding: {txid}")
        return

    for swap in record["swaps"]:
        txid = swap["funding_txid"]
        funding_confirmations = confirmations(args.cookie_file, txid) or 0
        spend_confirmations = confirmations(args.cookie_file, swap["spend_txid"]) or 0
        print(f"{swap['path']} funding confirmations: {funding_confirmations}; "
              f"spend confirmations: {spend_confirmations}")
        if args.phase == "settle" and txid in record["funding_submitted"] \
                and funding_confirmations >= 1 \
                and swap["spend_txid"] not in record["spends_submitted"]:
            if swap["path"] == "refund" and chain["blocks"] < swap["refund_height"]:
                print(f"Refund waits for height {swap['refund_height']}; tip is {chain['blocks']}")
                continue
            spent = swap["spend_txid"]
            if confirmations(args.cookie_file, spent) is None:
                broadcast = rpc(args.cookie_file, "sendrawtransaction", [swap["spend_hex"]])
                assert str(broadcast) == spent
            record["spends_submitted"].append(spent)
            save_record(args.record, record)
            print(f"Recorded {swap['path']} spend: {spent}")
    if args.phase == "status" and all((confirmations(args.cookie_file, swap["spend_txid"]) or 0) >= 1
                                      for swap in record["swaps"]):
        print("Both claim and refund spends are confirmed")


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        print(f"Devnet proof stopped: {error}", file=sys.stderr)
        raise SystemExit(1)
