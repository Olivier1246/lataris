#!/usr/bin/env bash
# The genesis ceremony (docs/GENESIS.md): main's launch block, made on launch day. It reads the latest Bitcoin
# block from two independent public sources that must agree, so the headline could not be known before that
# block existed; builds main's genesis for that headline and the launch time; checks it independently; writes it
# into the code, the specification, the Python reference, the website's facts and the result file; regenerates
# the vectors that embed it; and prints the new hash and the release checklist. Devnet and regtest keep the
# test networks' genesis. Genesis is exempt from proof of work and is not mined (ADR 0022): its nonce is 0.
#
#   scripts/genesis_ceremony.sh --launch now|UNIX|YYYY-MM-DDTHH:MM:SSZ [--btc-source URL]... [--dry-run]
#   scripts/genesis_ceremony.sh --verify FILE      re-check a result file (contrib/genesis/main-result.json)
#   scripts/genesis_ceremony.sh --verify-current   re-check the three genesis blocks SPEC §6.1 states today
#   scripts/genesis_ceremony.sh --self-test        check that the files it writes can be read back
#
# --launch is main's genesis time: now, or a later time; never one before the run. --btc-source (twice or more)
# names Esplora APIs of independent operators (default: Blockstream's and mempool.space's); each must be https://
# (http:// only on this computer). --dry-run reads the sources and prints the headline and time, changing nothing.
# The block comes from crates/ltr-consensus/examples/mine_genesis.rs through scripts/heavy.sh. The checks are
# Python written from docs/SPEC.md (§1-§3, §6), sharing no code with the node: they rebuild each block from the
# message, time, bits and nonce, hash it, and check its bits against SPEC's genesis bits and pow_limit and its
# nonce against 0. The sources are read with GET requests only.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD

usage() {
  sed -n '9,12p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

mode="" launch="" verify_file="" dry_run=0 threads=4
sources=()
while [ $# -gt 0 ]; do
  case "$1" in
    --launch) [ $# -ge 2 ] || usage; mode=ceremony; launch=$2; shift 2 ;;
    --btc-source) [ $# -ge 2 ] || usage; sources+=("$2"); shift 2 ;;
    --dry-run) dry_run=1; shift ;;
    --threads) [ $# -ge 2 ] || usage; threads=$2; shift 2 ;;
    --verify) [ $# -ge 2 ] || usage; mode=verify; verify_file=$2; shift 2 ;;
    --verify-current) mode=verify-current; shift ;;
    --self-test) mode=self-test; shift ;;
    -h|--help) usage ;;
    *) echo "genesis_ceremony: unknown argument $1" >&2; usage ;;
  esac
done
[ -n "$mode" ] || usage
[ ${#sources[@]} -gt 0 ] || sources=(https://blockstream.info/api https://mempool.space/api)

read -r -d '' PY <<'PYEOF' || true
import datetime, difflib, hashlib, json, os, re, struct, subprocess, sys, time as _time
import urllib.error, urllib.parse, urllib.request

ROOT = os.environ["ROOT"]
SPEC = os.path.join(ROOT, "docs", "SPEC.md")
PARAMS = os.path.join(ROOT, "crates", "ltr-consensus", "src", "params.rs")
REF = os.path.join(ROOT, "scripts", "vectors", "consensus_ref.py")
RESULT = os.path.join(ROOT, "contrib", "genesis", "main-result.json")
FACTS = os.path.join(ROOT, "apps", "website", "src", "facts.ts")
NETWORKS = os.path.join(ROOT, "apps", "website", "src", "networks.ts")
NETS = ("main", "devnet", "regtest")
MAX_FUTURE = 7200  # [BLK-8]
STALE_BLOCK = 3 * 3600  # the latest Bitcoin block both sources show is at most this old
MIN_DIGITS = 24  # of the Bitcoin block's hash in the message: 96 bits nobody could guess beforehand


def die(msg):
    print(f"genesis_ceremony: {msg}", file=sys.stderr)
    sys.exit(1)


# ---- SPEC §1-§3, §6, written from the text --------------------------------------------------------
def sha256(b):
    return hashlib.sha256(b).digest()


def tagged(tag, msg):  # [HASH-1]
    t = sha256(tag.encode())
    return sha256(t + t + msg)


def compact_size(n):  # [SER-1]
    if n < 0xFD:
        return bytes([n])
    if n <= 0xFFFF:
        return b"\xfd" + struct.pack("<H", n)
    if n <= 0xFFFFFFFF:
        return b"\xfe" + struct.pack("<I", n)
    return b"\xff" + struct.pack("<Q", n)


def var_bytes(b):  # [SER-3]
    return compact_size(len(b)) + b


def target(bits):  # [POW-1], the compact encoding
    size, word = bits >> 24, bits & 0x007FFFFF
    t = word >> (8 * (3 - size)) if size <= 3 else word << (8 * (size - 3))
    if (word and bits & 0x00800000) or t == 0 or t >= 1 << 256:
        die(f"bits {bits:#010x} is not a valid compact target")
    return t


def genesis_header(network, message, time, bits, nonce):
    """SPEC §6.1: version 1, prev 0^32, one coinbase with lock_time 0, witness [network name], one
    data-carrier output of value 0 holding the message."""
    txin = bytes(32) + struct.pack("<I", 0xFFFFFFFF) + struct.pack("<I", 0xFFFFFFFF)  # null prevout, sequence
    lock = bytes([0x00]) + var_bytes(message)  # OutputLock: version 0 (data carrier) + program
    txout = struct.pack("<Q", 0) + lock
    base = struct.pack("<I", 1) + compact_size(1) + txin + compact_size(1) + txout + struct.pack("<Q", 0)
    wire = base + compact_size(1) + var_bytes(network.encode())  # one Witness: Vec<Bytes> of one item
    txid, wtxid = tagged("LTR/txid", base), tagged("LTR/wtxid", wire)  # [TX-1]
    # [HASH-4]: the merkle root of one leaf is the leaf. [BLK-3]: merkle and witness roots.
    return struct.pack("<I", 1) + bytes(32) + txid + wtxid + struct.pack("<QIQ", time, bits, nonce)


def block_hash(header):  # [HASH-3]; displayed in natural byte order, [CONV-2]
    assert len(header) == 120
    return sha256(sha256(header))


# ---- what SPEC §6.1 says today --------------------------------------------------------------------
def spec_table_row(text, label):
    m = re.search(r"^\| " + re.escape(label) + r"[^|]*\|(.*)$", text, re.M)
    if not m:
        die(f"SPEC §6.1 has no row {label!r}")
    cells = [c.strip().strip("`") for c in m.group(1).split("|")[:3]]
    return dict(zip(NETS, cells))


# SPEC §6.1 states main's genesis (the launch block) and the test networks' (devnet and regtest) in two items.
MAIN_RE = re.compile(r"\*\*Main, the launch block:\*\*\s+`time = (\d+)`\s+\([^)]*\),\s+the (\d+)-byte message\s+"
                     r'`"([^"`]*)"`;\s+hash\s+`([0-9a-f]{64})`')
TEST_RE = re.compile(r"\*\*The test networks \(devnet and regtest\):\*\*\s+`time = (\d+)`\s+\([^)]*\),\s+the (\d+)-byte "
                     r'message\s+`"([^"`]*)"`;\s+hashes devnet\s+`([0-9a-f]{64})`,\s+regtest\s+`([0-9a-f]{64})`')


def spec_facts(text=None):
    """The genesis facts SPEC §6.1 states: of the file, or of `text` (a SPEC this script wrote).
    `blocks` holds each network's genesis as {time, message, hash}."""
    if text is None:
        text = open(SPEC, encoding="utf-8").read()
    bits = {n: int(v, 16) for n, v in spec_table_row(text, "genesis bits").items()}
    limit = {n: int(v, 16) for n, v in spec_table_row(text, "pow_limit (compact)").items()}
    nonces = {n: int(v.replace(",", "")) for n, v in spec_table_row(text, "genesis nonce").items()}
    main, test = MAIN_RE.search(text), TEST_RE.search(text)
    if not (main and test):
        die("SPEC §6.1 no longer states the genesis times, messages and hashes in the expected words")
    for m in (main, test):
        if int(m.group(2)) != len(m.group(3).encode()):
            die("SPEC §6.1 states a message length that is not the message's")
    blocks = {"main": {"time": int(main.group(1)), "message": main.group(3), "hash": main.group(4)}}
    for n, h in zip(("devnet", "regtest"), test.groups()[3:]):
        blocks[n] = {"time": int(test.group(1)), "message": test.group(3), "hash": h}
    return {"bits": bits, "pow_limit": limit, "nonces": nonces, "blocks": blocks}


def message_problem(msg):
    """Why `msg` cannot be a genesis message, or None. SPEC §6.1 states it as `"<msg>"` in a code
    span, which `spec_facts` reads back: a double quote or a backtick inside would end that span early,
    and every later --verify would fail. So they are refused, like anything outside printable ASCII."""
    if not isinstance(msg, str) or not msg:
        return "the message is empty"
    if any(not 0x20 <= ord(c) <= 0x7E for c in msg):
        return "the headline must be printable ASCII: it becomes a Rust byte string"
    if '"' in msg or "`" in msg:
        return "the headline must not contain a double quote or a backtick: SPEC §6.1 quotes it in a code span"
    if len(msg.encode()) > 80:
        return f"the headline is {len(msg.encode())} bytes; a data carrier holds at most 80 ([LOCK-1])"
    return None


def check(blocks, facts, quiet=False):
    """Re-check each genesis block of `blocks` (network -> {message, time, bits, nonce, hash}) from its
    message, time, bits and nonce."""
    ok = True
    for n, r in blocks.items():
        problem = message_problem(r.get("message"))
        if problem:
            die(f"{n}: {problem}")
        bits, nonce = int(r["bits"], 16), int(r["nonce"])
        h = block_hash(genesis_header(n, r["message"].encode("ascii"), int(r["time"]), bits, nonce))
        lines = []
        if bits != facts["bits"][n]:
            lines.append(f"bits {bits:#010x} are not SPEC's genesis bits {facts['bits'][n]:#010x}")
        if target(bits) > target(facts["pow_limit"][n]):
            lines.append("target above pow_limit")
        if nonce != 0:
            lines.append(f"nonce {nonce}: genesis is exempt from proof of work and not mined; its nonce is 0")
        if r.get("hash") is not None and h.hex() != r["hash"]:
            lines.append(f"the block hashes to {h.hex()}, not {r['hash']}")
        if lines:
            ok = False
            print(f"  {n}: FAIL: " + "; ".join(lines))
        elif not quiet:
            print(f"  {n}: ok  nonce {nonce}  hash {h.hex()}")
    return ok


def iso(t):
    return datetime.datetime.fromtimestamp(t, datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


# ---- the launch time and the headline ----------------------------------------------------------------
def launch_time(text, now):
    """`--launch`: "now", Unix seconds, or YYYY-MM-DDTHH:MM:SSZ; never before `now`."""
    if text == "now":
        return now
    if re.fullmatch(r"\d+", text):
        t = int(text)
    else:
        try:
            t = int(datetime.datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ")
                    .replace(tzinfo=datetime.timezone.utc).timestamp())
        except ValueError:
            die(f"--launch {text!r}: now, Unix seconds, or a UTC time as YYYY-MM-DDTHH:MM:SSZ")
    if t < now:
        die(f"--launch {iso(t)} is before now ({iso(now)}): the launch is now or later, never earlier than the run")
    return t


def source_problem(url):
    p = urllib.parse.urlsplit(url)
    if p.scheme == "https" and p.hostname:
        return None
    if p.scheme == "http" and p.hostname in ("127.0.0.1", "localhost", "::1"):
        return None
    return f"{url}: a source is https:// (plain http:// only on this computer)"


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):  # a source answers itself, or not at all
        return None


_OPENER = urllib.request.build_opener(_NoRedirect)


def get(base, path):
    req = urllib.request.Request(base.rstrip("/") + path, headers={"User-Agent": "lataris-genesis-ceremony"})
    with _OPENER.open(req, timeout=20) as r:
        if r.status != 200:
            raise OSError(f"status {r.status}")
        return r.read(65536)


def bitcoin_tip(base):
    """The latest block an Esplora API shows: (height, hash, time). Its hash first, then that block, so a block
    found in between cannot mix two tips."""
    h = get(base, "/blocks/tip/hash").decode("ascii", "replace").strip()
    if not re.fullmatch(r"[0-9a-f]{64}", h):
        raise ValueError(f"the tip hash {h[:80]!r} is not 64 hex digits")
    b = json.loads(get(base, f"/block/{h}"))
    if b.get("id") != h or not isinstance(b.get("height"), int) or not isinstance(b.get("timestamp"), int):
        raise ValueError("the tip block's id, height or time is missing or not the tip's")
    return b["height"], h, b["timestamp"]


def agreed_tip(sources, attempts, pause):
    """The latest Bitcoin block, once every source shows the same one; refused if they keep disagreeing or one
    cannot be read."""
    if len(sources) < 2:
        die("two independent sources at least (--btc-source twice)")
    for u in sources:
        problem = source_problem(u)
        if problem:
            die(problem)
    hosts = [urllib.parse.urlsplit(u).netloc for u in sources]
    if len(set(hosts)) != len(hosts):
        die("the sources must be different servers: " + ", ".join(sources))
    last = {}
    for attempt in range(attempts):
        if attempt:
            _time.sleep(pause)
        last = {}
        for u in sources:
            try:
                last[u] = bitcoin_tip(u)
            except (OSError, ValueError, urllib.error.URLError) as e:
                last[u] = e
        answers = set(v[:2] for v in last.values() if isinstance(v, tuple))
        if all(isinstance(v, tuple) for v in last.values()) and len(answers) == 1:
            height, h = answers.pop()
            return height, h, min(v[2] for v in last.values())
    bad = [f"{u}: cannot be read ({v})" for u, v in last.items() if not isinstance(v, tuple)]
    if bad:
        die("a source is unreachable, so the headline cannot be checked: " + "; ".join(bad))
    die("the sources disagree on the latest Bitcoin block: "
        + "; ".join(f"{u}: block {v[0]} {v[1]}" for u, v in last.items()) + ". Nothing was changed")


def headline(date, height, h):
    """`Lataris genesis <date>: Bitcoin block <height> <digits>`: the block's hash without its leading zeros, as
    many digits as the 80 bytes of a data carrier leave ([LOCK-1])."""
    prefix = f"Lataris genesis {date}: Bitcoin block {height} "
    digits = h.lstrip("0")[: 80 - len(prefix)]
    if len(digits) < MIN_DIGITS:
        die(f"only {len(digits)} digits of the block's hash fit the message")
    return prefix + digits


# ---- writing the files ------------------------------------------------------------------------------
def rust_bytes_literal(s):
    return 'b"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def underscores(n):
    return f"{n:_}"


def replace_once(text, old, new, what):
    count = text.count(old)
    if count != 1:
        die(f"{what}: expected exactly one {old!r}, found {count}: the file changed shape; update this script")
    return text.replace(old, new)


def sub_once(text, pattern, new, what):
    out, count = re.subn(pattern, lambda _m: new, text, flags=re.M)
    if count != 1:
        die(f"{what}: expected exactly one match of {pattern!r}, found {count}: update this script")
    return out


def new_files(result, facts):
    """Every file that states main's genesis, rewritten for `result` (message, time, hash): params.rs (the genesis
    no longer provisional), SPEC §6.1, the Python reference, the result file and the website's facts."""
    old = facts["blocks"]["main"]
    msg, t, h = result["message"], int(result["time"]), result["hash"]
    out = {}

    p = open(PARAMS, encoding="utf-8").read()
    p = replace_once(p, f"pub const MAIN_GENESIS_TIME: u64 = {underscores(old['time'])};",
                     f"pub const MAIN_GENESIS_TIME: u64 = {underscores(t)};", "params.rs MAIN_GENESIS_TIME")
    p = replace_once(p, f"/// Main's genesis timestamp: {iso(old['time'])}", f"/// Main's genesis timestamp: {iso(t)}",
                     "params.rs MAIN_GENESIS_TIME comment")
    p = replace_once(p, f"pub const MAIN_GENESIS_MESSAGE: &[u8] =\n    {rust_bytes_literal(old['message'])};",
                     f"pub const MAIN_GENESIS_MESSAGE: &[u8] =\n    {rust_bytes_literal(msg)};", "params.rs MAIN_GENESIS_MESSAGE")
    if provisional():
        p = replace_once(p, "pub const MAIN_GENESIS_PROVISIONAL: bool = true;",
                         "pub const MAIN_GENESIS_PROVISIONAL: bool = false;", "params.rs MAIN_GENESIS_PROVISIONAL")
    else:
        # After the launch only --self-test comes here (a ceremony is refused before it reads a source): the flag
        # is false already, and stays.
        replace_once(p, "pub const MAIN_GENESIS_PROVISIONAL: bool = false;",
                     "pub const MAIN_GENESIS_PROVISIONAL: bool = false;", "params.rs MAIN_GENESIS_PROVISIONAL")
    p = replace_once(p, f"assert_eq!(MAIN_GENESIS_MESSAGE.len(), {len(old['message'].encode())});",
                     f"assert_eq!(MAIN_GENESIS_MESSAGE.len(), {len(msg.encode())});", "params.rs message length test")
    p = replace_once(p, f"assert_eq!(MAIN_GENESIS_TIME, {underscores(old['time'])});",
                     f"assert_eq!(MAIN_GENESIS_TIME, {underscores(t)});", "params.rs time test")
    p = replace_once(p, f'"{old["hash"]}"', f'"{h}"', "params.rs main hash")
    out[PARAMS] = p

    s = open(SPEC, encoding="utf-8").read()
    item = MAIN_RE.search(s).group(0)
    new_item = item.replace(f"`time = {old['time']}`", f"`time = {t}`")
    new_item = re.sub(r"\(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", f"({iso(t)}", new_item, count=1)
    new_item = new_item.replace(f"{len(old['message'].encode())}-byte message", f"{len(msg.encode())}-byte message")
    new_item = new_item.replace(f'`"{old["message"]}"`', f'`"{msg}"`')
    new_item = new_item.replace(f"`{old['hash']}`", f"`{h}`")
    out[SPEC] = replace_once(s, item, new_item, "SPEC main genesis")

    r = open(REF, encoding="utf-8").read()
    r = sub_once(r, r"^MAIN_GENESIS_TIME = [0-9_]+  # .*$", f"MAIN_GENESIS_TIME = {underscores(t)}  # {iso(t)}, the launch",
                 "consensus_ref.py time")
    r = replace_once(r, f"MAIN_MESSAGE = {rust_bytes_literal(old['message'])}", f"MAIN_MESSAGE = {rust_bytes_literal(msg)}",
                     "consensus_ref.py message")
    out[REF] = r

    out[RESULT] = json.dumps(result, indent=2) + "\n"

    f = open(FACTS, encoding="utf-8").read()
    f = sub_once(f, r'^  hash: "[0-9a-f]{64}",$', f'  hash: "{h}",', "facts.ts MAIN_GENESIS.hash")
    f = sub_once(f, r"^  time: [0-9_]+,$", f"  time: {underscores(t)},", "facts.ts MAIN_GENESIS.time")
    f = sub_once(f, r'^  message: "[^"\n]*",$', f"  message: {json.dumps(msg)},", "facts.ts MAIN_GENESIS.message")
    # As for params.rs above: true before the launch, false (and kept) after it.
    f = sub_once(f, r"^  provisional: true,$" if provisional() else r"^  provisional: false,$", "  provisional: false,",
                 "facts.ts MAIN_GENESIS.provisional")
    out[FACTS] = f

    n = open(NETWORKS, encoding="utf-8").read()
    n, count = re.subn(r'^(  \{ name: "main", .*genesisTime: )[0-9_]+( \},)$',
                       lambda m: f"{m.group(1)}{underscores(t)}{m.group(2)}", n, flags=re.M)
    if count != 1:
        die("networks.ts: expected one main network line with its genesisTime: update this script")
    out[NETWORKS] = n
    return out


def round_trip(files, result):
    """What the written SPEC, Python reference and website facts would state differently from `result`: empty
    when every later --verify and --verify-current can read them back."""
    import ast
    got = spec_facts(files[SPEC])["blocks"]["main"]
    bad = []
    if got["message"] != result["message"]:
        bad.append(f"SPEC message reads back as {got['message']!r}")
    if got["time"] != int(result["time"]):
        bad.append(f"SPEC time reads back as {got['time']}")
    if got["hash"] != result["hash"]:
        bad.append(f"SPEC main hash reads back as {got['hash']}")
    m = re.search(r"^MAIN_MESSAGE = (b\".*\")$", files[REF], re.M)
    if not m or ast.literal_eval(m.group(1)) != result["message"].encode():
        bad.append("consensus_ref.py MAIN_MESSAGE does not read back")
    m = re.search(r'^  message: ("[^"\n]*"),$', files[FACTS], re.M)
    if not m or json.loads(m.group(1)) != result["message"]:
        bad.append("facts.ts MAIN_GENESIS.message does not read back")
    return bad


def also_mentions(old):
    """Every file under the repository that still names the old genesis values."""
    needles = [old["message"], old["hash"], str(old["time"]), underscores(old["time"])]
    skip_dirs = {".git", "target", "node_modules", "dist", "__pycache__", "corpus", "artifacts"}
    found = []
    for base, dirs, names in os.walk(ROOT):
        dirs[:] = [d for d in dirs if d not in skip_dirs and not d.startswith("target")]
        for name in names:
            path = os.path.join(base, name)
            try:
                if os.path.getsize(path) > 50_000_000:
                    continue
                text = open(path, encoding="utf-8").read()
            except (UnicodeDecodeError, OSError):
                continue
            hits = [n for n in needles if n in text]
            if hits:
                found.append(os.path.relpath(path, ROOT))
    return sorted(found)


def self_test(facts):
    """Write the files for awkward but allowed messages, read them back, and check that the refused ones are
    refused and that a headline fits. Reads the tracked files; writes nothing."""
    allowed = ["a", "Lataris genesis 2027-01-15: 'Bank bailout' \\ back|slash {x} $y #z !w",
               "x" * 80, " leading and trailing spaces ",
               headline("2026-12-20", 1_234_567, "0" * 19 + ("1a2b3c4d5e6f7890" * 3)[:45])]
    refused = ['say "hi"', "tick ` mark", "caf\u00e9", "x" * 81, ""]
    failures = []
    for msg in allowed:
        problem = message_problem(msg)
        if problem:
            failures.append(f"{msg!r} refused: {problem}")
            continue
        res = {"network": "main", "message": msg, "time": facts["blocks"]["main"]["time"] + 60,
               "bits": f"{facts['bits']['main']:#010x}", "nonce": 0, "hash": format(1, "064x")}
        bad = round_trip(new_files(res, facts), res)
        failures.extend(f"{msg!r}: {b}" for b in bad)
    failures.extend(f"{msg!r} accepted" for msg in refused if message_problem(msg) is None)
    for f in failures:
        print(f"  FAIL: {f}")
    print(f"self-test: {len(allowed)} messages written and read back, {len(refused)} refused: "
          + ("FAILED" if failures else "ok"))
    sys.exit(1 if failures else 0)


def provisional():
    m = re.search(r"^pub const MAIN_GENESIS_PROVISIONAL: bool = (true|false);$", open(PARAMS, encoding="utf-8").read(), re.M)
    if not m:
        die("params.rs has no MAIN_GENESIS_PROVISIONAL")
    return m.group(1) == "true"


def checklist(res, written):
    rel = lambda p: os.path.relpath(p, ROOT)
    b = res["bitcoin"]
    print(f"""
Main's genesis: {res['hash']}
  time     {res['time']} ({iso(int(res['time']))})
  message  {res['message']}
  Bitcoin  block {b['height']} {b['hash']} ({iso(b['time'])}), as {' and '.join(b['sources'])} showed it

Written: {', '.join(rel(p) for p in written)}, and testdata/consensus/consensus.json regenerated.

Now, without pausing (until the hash is public, only this machine knows it; docs/GENESIS.md):
  1. Check and commit: scripts/heavy.sh cargo test -p ltr-consensus (genesis_hashes_are_pinned, the consensus
     vectors), the website's unit tests (pnpm --filter @ltr/website test), then
     git add -A crates/ltr-consensus docs/SPEC.md scripts/vectors testdata/consensus contrib/genesis apps/website/src
     git commit -m "main: the launch block, Bitcoin block {b['height']}"; push it and the v<version> tag.
  2. The release build on GitHub: the tag starts release-desktop.yml and release-android.yml; scripts/release.sh
     --in-image builds the rest (docs/RELEASE.md, "Making one").
  3. Sign: two maintainers sign SHA256SUMS, SHA256SUMS.macos, SHA256SUMS.android, SHA256SUMS.wallet,
     SHA256SUMS.wallet-testnet and latest.json; scripts/release.sh --verify dist; scripts/publish_release.sh --create.
  4. Deploy: contrib/deploy/README.md, the runbook from step 7 (render and provision, then the first blocks).
Anyone can check the block: scripts/genesis_ceremony.sh --verify contrib/genesis/main-result.json""")


def main():
    cmd = sys.argv[1]
    facts = spec_facts()
    if cmd == "verify-current":
        current = {n: dict(facts["blocks"][n], bits=f"{facts['bits'][n]:#010x}", nonce=facts["nonces"][n])
                   for n in NETS}
        for n in NETS:
            b = facts["blocks"][n]
            print(f"SPEC §6.1 today, {n}: time {b['time']} ({iso(b['time'])}), message {b['message']!r}")
        sys.exit(0 if check(current, facts) else 1)
    if cmd == "headline":
        # The launch time is checked first, so a time in the past is refused before any request.
        given, sources = sys.argv[2], sys.argv[3:]
        if not provisional():
            die("main's genesis is no longer provisional (MAIN_GENESIS_PROVISIONAL = false): a new genesis is a new network")
        launch_time(given, int(_time.time()))
        attempts = int(os.environ.get("LTR_CEREMONY_ATTEMPTS", "3"))
        pause = float(os.environ.get("LTR_CEREMONY_PAUSE_SECS", "20"))
        height, h, btime = agreed_tip(sources, attempts, pause)
        now = int(_time.time())
        if now - btime > STALE_BLOCK:
            die(f"the latest block the sources agree on, {height}, is from {iso(btime)}: a source is behind")
        if given != "now" and launch_time(given, now) < now:
            die("the launch time passed while the sources were read: give a later one")
        t = launch_time(given, now)
        msg = headline(iso(t)[:10], height, h)
        problem = message_problem(msg)
        if problem:
            die(problem)
        if t - now > MAX_FUTURE:
            print(f"note: blocks are accepted from {iso(t - MAX_FUTURE + 1)}; from the moment this genesis is "
                  "published until then, anyone holding it can mine ahead. Publish it no earlier than two hours "
                  "before the launch, or launch sooner.", file=sys.stderr)
        print(json.dumps({"message": msg, "time": t,
                          "bitcoin": {"height": height, "hash": h, "time": btime, "sources": sources}}))
        return
    if cmd == "result":
        head = json.load(open(sys.argv[2], encoding="utf-8"))
        res = None
        for line in sys.stdin.read().splitlines():
            m = re.fullmatch(r"main: bits (0x[0-9a-f]{8}) nonce (\d+) hash ([0-9a-f]{64})", line.strip())
            if m:
                res = {"format": "lataris-genesis-result", "version": 2, "network": "main", "message": head["message"],
                       "time": head["time"], "bits": m.group(1), "nonce": int(m.group(2)), "hash": m.group(3),
                       "bitcoin": head["bitcoin"]}
        if res is None:
            die("the block builder did not report main")
        print(json.dumps(res, indent=2))
        return
    if cmd == "verify":
        res = json.load(open(sys.argv[2], encoding="utf-8"))
        if res.get("format") != "lataris-genesis-result" or res.get("version") != 2 or res.get("network") != "main":
            die("not a lataris-genesis-result file, version 2, for main")
        print(f"checking main: time {res['time']} ({iso(int(res['time']))}), message {res['message']!r}")
        if "bitcoin" in res:
            b = res["bitcoin"]
            print(f"  its headline quotes Bitcoin block {b['height']} {b['hash']}: compare it with any Bitcoin explorer")
        sys.exit(0 if check({"main": res}, facts) else 1)
    if cmd == "self-test":
        self_test(facts)
        return
    if cmd == "apply":
        res = json.load(open(sys.argv[2], encoding="utf-8"))
        problem = message_problem(res.get("message"))
        if problem:
            die(problem)
        old = facts["blocks"]["main"]
        files = new_files(res, facts)
        bad = round_trip(files, res)
        if bad:
            die("the files would not read back (" + "; ".join(bad) + "): nothing written")
        for path, text in files.items():
            with open(path, "w", encoding="utf-8") as fh:
                fh.write(text)
        json.dump(old, open(sys.argv[3], "w", encoding="utf-8"))
        return
    if cmd == "finish":
        res = json.load(open(sys.argv[2], encoding="utf-8"))
        old = json.load(open(sys.argv[3], encoding="utf-8"))
        left = also_mentions(old)
        if left:
            print("\nThese files still name the old genesis (its message, time or hash); update them before the commit:")
            for rel in left:
                print(f"  {rel}")
        written = [PARAMS, SPEC, REF, RESULT, FACTS, NETWORKS]
        checklist(res, written)
        sys.exit(1 if left else 0)
    die(f"unknown command {cmd}")


main()
PYEOF

py() { ROOT="$ROOT" python3 -I -c "$PY" "$@"; }

case "$mode" in
  verify-current) py verify-current ;;
  self-test) py self-test ;;
  verify) py verify "$verify_file" ;;
  ceremony)
    case "$threads" in ''|*[!0-9]*|0) echo "genesis_ceremony: --threads must be a whole number above 0" >&2; exit 2 ;; esac
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    echo "Reading the latest Bitcoin block from: ${sources[*]}"
    py headline "$launch" "${sources[@]}" > "$work/headline.json"
    message=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["message"])' "$work/headline.json")
    time=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["time"])' "$work/headline.json")
    echo "Headline: $message"
    echo "Time:     $time ($(date -u -d "@$time" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || echo "$time"))"
    if [ "$dry_run" = 1 ]; then
      echo "Dry run: nothing built or written."
      exit 0
    fi
    # The files the ceremony writes must hold no change of anyone's: it overwrites them.
    if ! git diff --quiet HEAD -- crates/ltr-consensus/src/params.rs docs/SPEC.md scripts/vectors/consensus_ref.py \
        contrib/genesis/main-result.json apps/website/src/facts.ts apps/website/src/networks.ts testdata/consensus/consensus.json; then
      echo "genesis_ceremony: the files it writes have uncommitted changes; commit or stash them first" >&2
      exit 1
    fi
    echo "Building main's genesis"
    HEAVY_LABEL=genesis-ceremony scripts/heavy.sh cargo run --release --locked -q -p ltr-consensus \
      --example mine_genesis -- "$threads" --message "$message" --time "$time" | tee "$work/miner.txt"
    py result "$work/headline.json" < "$work/miner.txt" > "$work/result.json"
    echo
    echo "Independent check (Python from SPEC, not the node's code):"
    py verify "$work/result.json"
    py apply "$work/result.json" "$work/old.json"
    python3 -I scripts/vectors/consensus_ref.py
    echo "SPEC §6.1 read back:"
    py verify-current
    py finish "$work/result.json" "$work/old.json"
    ;;
esac
