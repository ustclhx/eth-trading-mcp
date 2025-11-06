#!/usr/bin/env python3
import argparse, json, os, subprocess, sys, time

DEFAULT_SERVER_CMD = ["cargo", "run", "--quiet"]
DEFAULT_RPC = "http://127.0.0.1:8545"
WETH = "0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"
USDC = "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"
TEST_ADDR = "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"

class MCP:
    def __init__(self, cmd, env=None):
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1, env=env)
        self._id = 0
        time.sleep(0.3)

    def req(self, method, params):
        self._id += 1
        msg = {"jsonrpc":"2.0","id":self._id,"method":method,"params":params}
        self.p.stdin.write(json.dumps(msg) + "\n"); self.p.stdin.flush()
        return self._read()

    def _read(self, timeout=12.0):
        end = time.time()+timeout
        while time.time()<end:
            line = self.p.stdout.readline()
            if not line:
                err = self.p.stderr.read() if self.p.stderr else ""
                raise RuntimeError(f"server closed.\n{err}")
            s=line.strip()
            if not s: continue
            try: return json.loads(s)
            except json.JSONDecodeError: continue
        raise TimeoutError("timeout")

    def close(self):
        if self.p and self.p.poll() is None:
            try: self.p.terminate(); self.p.wait(timeout=2.0)
            except: self.p.kill()

def assert_ok(r, name=""):
    if "error" in r: raise AssertionError(f"{name} JSON-RPC error: {r['error']}")
    if "result" not in r: raise AssertionError(f"{name} missing result")
    return r["result"]

def unwrap_call(res, name=""):
    # We serialize as {"Ok": {...}} | {"Error": {...}}; fall back to {"content": {...}}
    if "Ok" in res: return res["Ok"]
    if "Error" in res: raise AssertionError(f"{name} tool error: {res['Error']}")
    if "content" in res: return res["content"]
    return res

def parse_wei(s):
    if "." in s:
        i,f=s.split(".",1); f=(f+"0"*18)[:18]; return int(i)*10**18+int(f)
    return int(s)*10**18

def run_tests(c, rpc, addr, weth, usdc):
    # tools/list
    r = c.req("tools/list", {})
    tools = assert_ok(r,"tools/list").get("tools",[])
    names = {t["name"] for t in tools}
    for need in ["get_balance","get_token_price","swap_tokens"]:
        assert need in names, f"missing tool {need}"
    print("✓ tools/list OK")

    # get_balance ETH
    r = c.req("tools/call", {"name":"get_balance","arguments":{"address":addr}})
    bal = unwrap_call(assert_ok(r,"get_balance(ETH)"), "get_balance(ETH)")
    assert bal["symbol"]=="ETH"
    float(bal["amount"])  # Decimal serialized to string/number
    print("✓ get_balance(ETH) OK")

    # get_balance USDC
    r = c.req("tools/call", {"name":"get_balance","arguments":{"address":addr,"token":usdc}})
    bal = unwrap_call(assert_ok(r,"get_balance(USDC)"), "get_balance(USDC)")
    assert int(bal["decimals"]) >= 0
    float(bal["amount"])
    print("✓ get_balance(USDC) OK")

    # get_token_price vs ETH  (PriceResponse { token, vs, price })
    r = c.req("tools/call", {"name":"get_token_price","arguments":{"token":usdc,"vs":"ETH","fee":3000}})
    pr = unwrap_call(assert_ok(r,"get_token_price(ETH)"), "get_token_price(ETH)")
    assert pr["vs"]=="ETH"
    assert float(pr["price"]) > 0.0
    print("✓ get_token_price(vs=ETH) OK")

    # swap_tokens (simulation only)
    r = c.req("tools/call", {"name":"swap_tokens","arguments":{
        "from_token": weth, "to_token": usdc,
        "amount": str(parse_wei("0.01")),
        "slippage_bps": 50,
        "use_v3": True,
        "v3_fee": 3000
    }})
    sw = unwrap_call(assert_ok(r,"swap_tokens"), "swap_tokens")
    assert int(sw["gas_estimate"]) >= 0
    assert int(sw["estimated_output"]) >= 0  # allow 0 on dummy forks; >0 on real forks
    print("✓ swap_tokens (simulate) OK")

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--server-cmd", nargs="+", default=DEFAULT_SERVER_CMD)
    ap.add_argument("--rpc", default=os.environ.get("ETH_RPC_URL", DEFAULT_RPC))
    ap.add_argument("--addr", default=TEST_ADDR)
    ap.add_argument("--weth", default=WETH)
    ap.add_argument("--usdc", default=USDC)
    args = ap.parse_args()

    env = os.environ.copy()
    env["ETH_RPC_URL"] = args.rpc
    # Needed for vs=USD path (optional): env["CHAINLINK_ETH_USD"]=<aggregator>
    print(f"Launching server: {' '.join(args.server_cmd)}  (ETH_RPC_URL={args.rpc})")

    c = MCP(args.server_cmd, env=env)
    try:
        run_tests(c, args.rpc, args.addr, args.weth, args.usdc)
        print("\nALL TESTS PASSED ✅")
    except Exception as e:
        print(f"\nTEST FAILED ❌: {e}", file=sys.stderr)
        if c.p and c.p.stderr:
            try:
                err = c.p.stderr.read()
                if err:
                    print("\n--- server stderr ---", file=sys.stderr)
                    print(err, file=sys.stderr)
            except Exception:
                pass
        sys.exit(1)
    finally:
        c.close()

if __name__ == "__main__":
    main()

