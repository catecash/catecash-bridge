#!/usr/bin/env python3
"""Private Zebra RPC for the controlled Mainnet swap; never prints signed hex."""
import json
import os
import pathlib
import shlex
import subprocess
import sys
import tempfile

HOST = "root@178.105.239.117"
KEY = "/Users/armenmerikyan/.ssh/catecash_mainnet_ed25519"
GENESIS = "050bf7476db81684aeb38337fc931bd8bc4480fde43fb0a14fef172f85c5c323"
REMOTE = """
import base64,json,sys,urllib.request,urllib.error
c=open("/var/lib/catecash-mainnet-candidate/.cache/zebra/.cookie").read().strip()
x=json.load(sys.stdin)
r=urllib.request.Request("http://127.0.0.1:34332/",data=json.dumps({"jsonrpc":"2.0","id":1,"method":x["method"],"params":x["params"]}).encode(),headers={"Authorization":"Basic "+base64.b64encode(c.encode()).decode(),"Content-Type":"application/json"})
try:
 print(json.dumps(json.load(urllib.request.urlopen(r,timeout=15))))
except urllib.error.HTTPError as e:
 print(e.read().decode())
"""

def rpc(method, params):
    proc = subprocess.run(
        ["ssh", "-i", KEY, "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes",
         "-o", "ConnectTimeout=8", HOST, "python3 -c " + shlex.quote(REMOTE)],
        input=json.dumps({"method": method, "params": params}), text=True,
        capture_output=True, timeout=30, check=True)
    response = json.loads(proc.stdout)
    if response.get("error"):
        raise RuntimeError(f"{method} failed: {response['error']}")
    return response["result"]

def transaction(txid):
    return rpc("getrawtransaction", [txid, 1])

def confirmed(txid, expected_hex, minimum):
    tx = transaction(txid)
    if tx["txid"] != txid or tx["hex"] != expected_hex:
        raise RuntimeError("onchain transaction differs from signed recovery record")
    count = tx.get("confirmations", 0)
    if count < minimum:
        raise RuntimeError(f"transaction has {count}/{minimum} confirmations")
    return tx

def save_flag(path, record, name):
    record[name] = True
    fd, temporary = tempfile.mkstemp(prefix=".swap-", dir=path.parent)
    try:
        os.fchmod(fd, 0o600)
        with os.fdopen(fd, "w") as file:
            json.dump(record, file, indent=2)
            file.write("\n")
            file.flush()
            os.fsync(file.fileno())
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)

def main():
    if len(sys.argv) != 3 or sys.argv[1] not in {
        "status", "broadcast-funding", "verify-funding", "broadcast-claim", "verify-claim"
    }:
        raise RuntimeError("usage: mainnet-cate-rpc.py <phase> <owner-only-record>")
    phase, path = sys.argv[1], pathlib.Path(sys.argv[2])
    if not path.is_absolute() or path.stat().st_mode & 0o077:
        raise RuntimeError("record must be an owner-only absolute path")
    record = json.loads(path.read_text())
    if record["network"] != "catecash-mainnet" or record["cate_genesis_hex"] != GENESIS:
        raise RuntimeError("record network mismatch")
    if rpc("getblockhash", [0]) != GENESIS:
        raise RuntimeError("node genesis mismatch")
    chain = rpc("getblockchaininfo", [])
    if chain["chain"] != "catecash-mainnet":
        raise RuntimeError("node chain mismatch")
    height = chain["blocks"]
    if phase == "status":
        print(json.dumps({"chain_height": height, "refund_height": record["cate_refund_height"],
            "funding_txid": record["cate_funding_txid"], "claim_txid": record["cate_claim_txid"]}))
        return
    if phase == "broadcast-funding":
        if height >= record["cate_refund_height"] - 60:
            raise RuntimeError("too close to CATE refund height to lock")
        txid = rpc("sendrawtransaction", [record["cate_funding_hex"]])
        if txid != record["cate_funding_txid"]:
            raise RuntimeError("broadcast funding txid mismatch")
        print(json.dumps({"broadcast_funding": txid, "height": height}))
        return
    funding = confirmed(record["cate_funding_txid"], record["cate_funding_hex"],
        10 if phase in {"broadcast-claim", "verify-claim"} else 1)
    lock = funding["vout"][0]
    if lock["valueZat"] != record["cate_atoms"] or lock["scriptPubKey"]["hex"] != record["cate_lock_script_hex"]:
        raise RuntimeError("confirmed CATE lock amount or script mismatch")
    if phase == "verify-funding":
        save_flag(path, record, "cate_lock_confirmed")
        print(json.dumps({"funding_txid": funding["txid"], "confirmations": funding["confirmations"], "height": height}))
        return
    if phase == "broadcast-claim":
        if height >= record["cate_refund_height"] - 20:
            raise RuntimeError("too close to CATE refund height to claim")
        txid = rpc("sendrawtransaction", [record["cate_claim_hex"]])
        if txid != record["cate_claim_txid"]:
            raise RuntimeError("broadcast claim txid mismatch")
        print(json.dumps({"broadcast_claim": txid, "height": height}))
        return
    claim = confirmed(record["cate_claim_txid"], record["cate_claim_hex"], 3)
    if claim["vin"][0]["txid"] != record["cate_funding_txid"] or claim["vin"][0]["vout"] != 0:
        raise RuntimeError("CATE claim spends wrong lock")
    if claim["vout"][0]["valueZat"] != record["cate_atoms"] - 10000 or \
            record["maker_cate_address"] not in claim["vout"][0]["scriptPubKey"].get("addresses", []):
        raise RuntimeError("CATE claim pays wrong wallet or amount")
    save_flag(path, record, "cate_claim_confirmed")
    print(json.dumps({"claim_txid": claim["txid"], "confirmations": claim["confirmations"], "height": height}))

if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        print(f"error: {error}", file=sys.stderr)
        sys.exit(1)
