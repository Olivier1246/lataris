#!/usr/bin/env bash
# Render each machine's configuration from the one settings file (contrib/deploy/README.md).
#
#   contrib/deploy/render.sh [--env FILE] [--out DIR] [--target native|docker] [MACHINE...]
#
# --env     the settings file (default contrib/deploy/site.env)
# --out     where to write (default contrib/deploy/out); each machine gets DIR/<machine>/, replaced whole
# --target  native (systemd units, the default) or docker (contrib/deploy/roles.compose.yml)
# MACHINE   machines to render, by name (the first role of each MACHINES item); default: every one
#
# The templates are in contrib/deploy/templates. They are filled in with envsubst, given the exact list
# of variables below, so any other "$" in them (Caddy's {$VAR}, Prometheus' {{ $labels }}) stays as it
# is. A machine's output mirrors where provision.sh installs it: etc/caddy/Caddyfile, etc/nftables.conf,
# etc/lataris/…, etc/prometheus/…, plus `roles` (one per line) and, for docker, compose.env.
# Nothing secret is rendered: passwords are drawn on the servers.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
templates="$here/templates"
env_file="$here/site.env"
out="$here/out"
target=native
machines_wanted=()

die() { echo "render.sh: $*" >&2; exit 2; }

while [ $# -gt 0 ]; do
  case "$1" in
    --env) [ $# -ge 2 ] || die "--env needs a file"; env_file="$2"; shift 2 ;;
    --out) [ $# -ge 2 ] || die "--out needs a directory"; out="$2"; shift 2 ;;
    --target) [ $# -ge 2 ] || die "--target needs native or docker"; target="$2"; shift 2 ;;
    -h|--help) sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option $1" ;;
    *) machines_wanted+=("$1"); shift ;;
  esac
done
case "$target" in native|docker) ;; *) die "--target is native or docker, not $target" ;; esac
command -v envsubst >/dev/null || die "envsubst is needed (Debian: apt install gettext-base)"
[ -f "$env_file" ] || die "no settings file $env_file"

# --- The settings: KEY=value lines, read as data (never executed). ------------------------------
# Only these keys are accepted. Each one is exported to envsubst and the commands below, so a key the
# kit does not know (PATH, LD_PRELOAD, BASH_ENV, …) is refused rather than passed on.
known_keys=" ACME_CA ACME_EMAIL ADMIN_SOURCES ALERT_DISK_PERCENT ALERT_EMAIL_FROM ALERT_EMAIL_TO
  ALERT_FAUCET_MIN_PAYOUTS ALERT_MIN_PEERS ALERT_NO_BLOCK_MINUTES ALERT_SMTP_HOST ALERT_SMTP_USER
  BACKUP_AGE_RECIPIENT BACKUP_KEEP DOCKER_CADDY_IP DOCKER_PROJECT DOCKER_SECRETS_DIR DOCKER_SUBNET DOMAIN
  EDGE_PROXY_CLIENT_HEADER EDGE_PROXY_SOURCES EXPLORER_HOST EXTRA_ADDNODE EXTRA_CADDY FAUCET_ALIAS_HOST FAUCET_AMOUNT FAUCET_HOST FAUCET_HOURLY_BUDGET
  FAUCET_POW_BITS INSTANCE MACHINES MAKER_BITCOIND_SHA256 MAKER_BITCOIND_URL MAKER_ETH_RPC MAKER_HOST
  MAKER_RATE_SATS_PER_LTR MAKER_SWAPLOCK_ADDRESS MAKER_SWAPLOCK_CODE_HASH MAKER_SWAPLOCK_FROM_BLOCK
  MINER_THREADS MONITOR_SOURCES NETWORK OPERATOR_CONTACT OPERATOR_NAME POOL_ADDRESS POOL_FEE_BPS
  POOL_HOST SEED1_HOST SEED2_HOST SEED3_HOST SSH_PORT STATUS_HOST TESTNET_ALONGSIDE WALLET_HOST WEBSITE_HOST
  WWW_HOST "
known_keys="${known_keys//$'\n'/ }"
declare -A S=()
lineno=0
while IFS= read -r line || [ -n "$line" ]; do
  lineno=$((lineno + 1))
  line="${line%$'\r'}"
  case "$line" in ''|'#'*) continue ;; esac
  [[ "$line" =~ ^([A-Z][A-Z0-9_]*)=(.*)$ ]] || die "$env_file:$lineno: not KEY=value: $line"
  key="${BASH_REMATCH[1]}"; val="${BASH_REMATCH[2]}"
  [[ "$known_keys" == *" $key "* ]] || die "$env_file:$lineno: unknown setting $key (contrib/deploy/README.md lists the settings)"
  if [[ "$val" =~ ^\"(.*)\"$ ]]; then val="${BASH_REMATCH[1]}"; fi
  [[ "$val" != *'$'* && "$val" != *'`'* ]] || die "$env_file:$lineno: \$ and \` are not allowed in values"
  S[$key]="$val"
done < "$env_file"

get() { printf '%s' "${S[$1]-}"; }
need() { [ -n "${S[$1]-}" ] || die "$env_file: $1 is empty${2:+ ($2)}"; }

host_re='^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z][a-z0-9-]*[a-z0-9]$'
# The web wallet's site: WALLET_HOST when the settings name one, else the network's own name under DOMAIN,
# testnet-wallet.<DOMAIN> on the testnet and wallet.<DOMAIN> on main (a browser wallet build per network,
# docs/RELEASE.md; provision.sh installs the network's build).
if [ -z "${S[WALLET_HOST]-}" ] && [ -n "${S[DOMAIN]-}" ]; then
  case "$(get NETWORK)" in
    main) S[WALLET_HOST]="wallet.$(get DOMAIN)" ;;
    *) S[WALLET_HOST]="testnet-wallet.$(get DOMAIN)" ;;
  esac
fi
for k in DOMAIN WEBSITE_HOST WWW_HOST EXPLORER_HOST WALLET_HOST STATUS_HOST POOL_HOST \
         SEED1_HOST SEED2_HOST SEED3_HOST; do
  need "$k"
  [[ "$(get "$k")" =~ $host_re ]] || die "$k=$(get "$k") is not a host name (lower case, with a dot)"
done
# The faucet's and the maker's names are checked when set, and needed when the role is used (below).
for k in FAUCET_HOST FAUCET_ALIAS_HOST MAKER_HOST; do
  [ -z "$(get "$k")" ] || [[ "$(get "$k")" =~ $host_re ]] || die "$k=$(get "$k") is not a host name (lower case, with a dot)"
done
# Main has no faucet and no faucet miner: their settings need no value there.
if [ "$(get NETWORK)" = main ]; then
  for kv in FAUCET_AMOUNT=1 FAUCET_HOURLY_BUDGET=30 FAUCET_POW_BITS=22 MINER_THREADS=0; do
    [ -n "${S[${kv%%=*}]-}" ] || S[${kv%%=*}]="${kv#*=}"
  done
fi
for k in SSH_PORT FAUCET_AMOUNT FAUCET_HOURLY_BUDGET FAUCET_POW_BITS MINER_THREADS POOL_FEE_BPS ALERT_NO_BLOCK_MINUTES \
         ALERT_MIN_PEERS ALERT_DISK_PERCENT ALERT_FAUCET_MIN_PAYOUTS BACKUP_KEEP; do
  need "$k"
  [[ "$(get "$k")" =~ ^[0-9]+(\.[0-9]+)?$ ]] || die "$k=$(get "$k") is not a number"
done
need NETWORK
# The ports are the network's own (crates/ltr-primitives/src/network.rs: P2P 47333 on main, 47433 on the
# testnet, RPC one below); check.sh holds this table to that file.
case "$(get NETWORK)" in
  main) port_base=473; net_flag=main ;;
  devnet) port_base=474; net_flag=devnet ;;
  regtest) port_base=475; net_flag=regtest ;;
  *) die "NETWORK is main, devnet (the public testnet) or regtest (the staging rehearsal)" ;;
esac
[ "$target" = docker ] || [ "$(get NETWORK)" != regtest ] || die "regtest is for --target docker (the staging rehearsal)"
# One settings file per network. Both networks may share machines (native only): the testnet then is an
# instance with names of its own ("-testnet": units, users, directories), main keeps the plain ones.
instance="$(get INSTANCE)"
case "$instance" in
  '') ;;
  testnet) [ "$(get NETWORK)" = devnet ] || die "INSTANCE=testnet is for NETWORK=devnet"
           [ "$target" = native ] || die "INSTANCE=testnet (the testnet on main's machines) is for the native units: the Docker variant runs one network per machine" ;;
  *) die "INSTANCE is empty or testnet" ;;
esac
alongside="$(get TESTNET_ALONGSIDE)"
case "$alongside" in
  ''|no) alongside=no ;;
  yes) [ "$(get NETWORK)" = main ] && [ "$target" = native ] || die "TESTNET_ALONGSIDE=yes is for NETWORK=main, native: main's machines also run the testnet (INSTANCE=testnet)" ;;
  *) die "TESTNET_ALONGSIDE is yes or no" ;;
esac
[ "$(get NETWORK)" != main ] || [ -z "$(get FAUCET_HOST)" ] || die "FAUCET_HOST: main has no faucet (its coins are not given away): leave it empty"
# The Docker variant's Compose project (its containers', volumes' and network's prefix): "lataris" unless
# the settings name another (the staging rehearsal does, so it never meets a real deployment's volumes).
compose_project="$(get DOCKER_PROJECT)"; compose_project="${compose_project:-lataris}"
[[ "$compose_project" =~ ^[a-z0-9][a-z0-9_-]*$ ]] || die "DOCKER_PROJECT=$compose_project: lower-case letters, digits, - and _"
need MACHINES
need OPERATOR_NAME
[[ "$(get OPERATOR_NAME)" != *'"'* && "$(get OPERATOR_CONTACT)" != *'"'* ]] || die "OPERATOR_* may not contain \""
if [ "$(get ACME_CA)" != internal ]; then
  need ACME_EMAIL "the certificate authority's contact address"
fi

# Address lists (MONITOR_SOURCES, ADMIN_SOURCES): IPv4 or IPv6 addresses or networks, comma-separated.
# sources KEY: sets src4 and src6.
sources() {
  local a items
  src4=(); src6=()
  IFS=',' read -r -a items <<< "$(get "$1")"
  for a in "${items[@]}"; do
    [ -n "$a" ] || continue
    if [[ "$a" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}(/[0-9]{1,2})?$ ]]; then src4+=("$a")
    elif [[ "$a" =~ ^[0-9a-fA-F:]+(/[0-9]{1,3})?$ && "$a" == *:* ]]; then src6+=("$a")
    else die "$1: $a is not an IP address or network"; fi
  done
}
sources MONITOR_SOURCES; mon4=("${src4[@]}"); mon6=("${src6[@]}")
monitoring=$(( ${#mon4[@]} + ${#mon6[@]} ))
# SSH only from these when set; from anywhere (rate-limited) when empty.
sources ADMIN_SOURCES; adm4=("${src4[@]}"); adm6=("${src6[@]}")

# --- A reverse proxy in front of the web sites (optional; README, "Behind a reverse proxy (optional)"). ----------
# EDGE_PROXY_SOURCES: the networks the proxy connects from (IPv4 and IPv6, address/length, comma-separated).
# EDGE_PROXY_CLIENT_HEADER: the request header in which it states the visitor's address (X-Forwarded-For when
# empty). Both empty, as shipped: nothing of this is rendered, and every file is what it was without them. Set:
# Caddy believes that header from those networks only (from anywhere else the connection's own address counts)
# and hands each service that counts visitors one X-Forwarded-For, the address it resolved; the firewall does not
# limit those networks' new connections to 80 and 443 per source. Native only.
# bits ADDRESS: the address as 32 or 128 characters 0 and 1; fails when ADDRESS is not a plainly written IPv4
# (no leading zeros) or IPv6 address (no zone, no embedded IPv4).
bits() {
  local a="$1" out="" g n i b left right
  local -a gs=() ls=() rs=()
  if [[ "$a" =~ ^(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})$ ]]; then
    for i in 1 2 3 4; do
      n="${BASH_REMATCH[$i]}"; [ "$n" -le 255 ] || return 1
      for ((b = 7; b >= 0; b--)); do out+=$(( (n >> b) & 1 )); done
    done
  elif [[ "$a" =~ ^[0-9a-fA-F:]+$ && "$a" == *:* ]]; then
    case "$a" in *::*::* | *:::*) return 1 ;; esac
    if [[ ( "$a" == :* && "$a" != ::* ) || ( "$a" == *: && "$a" != *:: ) ]]; then return 1; fi
    if [[ "$a" == *::* ]]; then
      left="${a%%::*}"; right="${a#*::}"
      [ -z "$left" ] || IFS=: read -r -a ls <<< "$left"
      [ -z "$right" ] || IFS=: read -r -a rs <<< "$right"
      n=$(( 8 - ${#ls[@]} - ${#rs[@]} )); [ "$n" -ge 1 ] || return 1
      gs=("${ls[@]}"); for ((i = 0; i < n; i++)); do gs+=(0); done; gs+=("${rs[@]}")
    else
      IFS=: read -r -a gs <<< "$a"; [ ${#gs[@]} -eq 8 ] || return 1
    fi
    for g in "${gs[@]}"; do
      [[ "$g" =~ ^[0-9a-fA-F]{1,4}$ ]] || return 1
      n=$((16#$g)); for ((b = 15; b >= 0; b--)); do out+=$(( (n >> b) & 1 )); done
    done
  else
    return 1
  fi
  printf '%s' "$out"
}
edge4=(); edge6=()
IFS=',' read -r -a items <<< "$(get EDGE_PROXY_SOURCES)"
for a in "${items[@]}"; do
  [ -n "$a" ] || die "EDGE_PROXY_SOURCES has an empty item"
  len=""; [[ "$a" != */* ]] || len="${a##*/}"
  b="$(bits "${a%/*}")" || die "EDGE_PROXY_SOURCES: $a is not an IPv4 or IPv6 network (address/length)"
  if [ -z "$len" ]; then len=${#b}
  elif ! [[ "$len" =~ ^(0|[1-9][0-9]{0,2})$ ]] || [ "$len" -gt ${#b} ]; then die "EDGE_PROXY_SOURCES: $a: the length is 0 to ${#b}"; fi
  # A proxy's networks are small; a wide one (a slip, or 0.0.0.0/0) would let most of the internet state any address.
  min=8; [ ${#b} = 32 ] || min=16
  [ "$len" -ge "$min" ] || die "EDGE_PROXY_SOURCES: $a is wider than /$min: anyone in it could state any visitor's address"
  [[ "${b:len}" =~ ^0*$ ]] || die "EDGE_PROXY_SOURCES: $a has bits set past /$len: write the network's first address"
  if [ ${#b} = 32 ]; then edge4+=("$a"); else edge6+=("$a"); fi
done
edge_header="$(get EDGE_PROXY_CLIENT_HEADER)"
if [ $(( ${#edge4[@]} + ${#edge6[@]} )) -eq 0 ]; then
  [ -z "$edge_header" ] || die "EDGE_PROXY_CLIENT_HEADER is set but EDGE_PROXY_SOURCES is empty: set both, or neither"
else
  edge_header="${edge_header:-X-Forwarded-For}"
  [[ "$edge_header" =~ ^[A-Za-z0-9][A-Za-z0-9-]{0,63}$ ]] || die "EDGE_PROXY_CLIENT_HEADER=$edge_header is not a header name (letters, digits, -)"
  [ "$target" = native ] || die "EDGE_PROXY_SOURCES: a reverse proxy in front is for the native units only: the Docker variant does not support it (leave it empty)"
fi
# One server, both networks: main's Caddyfile (which holds the trust) and main's firewall serve the testnet's sites
# too, and the testnet's file renders its sites' part. The two files must agree: checked when the other network's
# file is beside this one under its usual name (site.env, site.testnet.env).
# file_value FILE KEY: KEY's value in another settings file (its last line, quotes taken off).
file_value() {
  local v; v="$(grep -E "^$2=" "$1" | tail -n 1 | tr -d '\r')" || true
  v="${v#*=}"; if [[ "$v" =~ ^\"(.*)\"$ ]]; then v="${BASH_REMATCH[1]}"; fi
  printf '%s' "$v"
}
sib=""
if [ "$(get INSTANCE)" = testnet ]; then sib="$(dirname "$env_file")/site.env"
elif [ "$(get TESTNET_ALONGSIDE)" = yes ]; then sib="$(dirname "$env_file")/site.testnet.env"; fi
if [ -n "$sib" ] && [ -f "$sib" ] && ! [ "$sib" -ef "$env_file" ] &&
   { { [ "$(get INSTANCE)" = testnet ] && [ "$(file_value "$sib" NETWORK)" = main ] && [ "$(file_value "$sib" TESTNET_ALONGSIDE)" = yes ]; } ||
     { [ "$(get TESTNET_ALONGSIDE)" = yes ] && [ "$(file_value "$sib" INSTANCE)" = testnet ]; }; }; then
  sib_sources="$(file_value "$sib" EDGE_PROXY_SOURCES)" sib_header="$(file_value "$sib" EDGE_PROXY_CLIENT_HEADER)"
  [ -z "$sib_sources" ] || sib_header="${sib_header:-X-Forwarded-For}"
  if [ "$sib_sources" != "$(get EDGE_PROXY_SOURCES)" ] || [ "$sib_header" != "$edge_header" ]; then
    die "EDGE_PROXY_SOURCES and EDGE_PROXY_CLIENT_HEADER differ between $env_file and $sib: both networks' sites are behind main's Caddy and firewall on these machines, so set the same two lines in both files"
  fi
fi

# --- Machines and roles. -------------------------------------------------------------------------
all_roles=(seed1 seed2 seed3 explorer faucet pool website status maker)
declare -A role_machine=() machine_roles=()
machine_order=()
IFS=',' read -r -a items <<< "$(get MACHINES)"
for item in "${items[@]}"; do
  [ -n "$item" ] || die "MACHINES has an empty item"
  IFS='+' read -r -a rs <<< "$item"
  name="${rs[0]}"
  for r in "${rs[@]}"; do
    # The documentation site and its role are gone: the documentation is in the public repository.
    [ "$r" != docs ] || die "MACHINES: there is no docs role any more (the documentation lives in the public repository): remove it"
    [[ " ${all_roles[*]} " == *" $r "* ]] || die "MACHINES: unknown role $r (roles: ${all_roles[*]})"
    [ -z "${role_machine[$r]-}" ] || die "MACHINES: role $r is on two machines"
    case "$r" in
      faucet) [ "$(get NETWORK)" != main ] || die "MACHINES: no faucet on main (the faucet and the demo maker are testnet-only)"
              need FAUCET_HOST "the faucet role is used" ;;
      maker) [ "$(get NETWORK)" != main ] || die "MACHINES: no maker on main: the demo maker is testnet-only (docs/MAKER.md)"
             need MAKER_HOST "the maker role is used" ;;
      website|status) [ -z "$instance" ] || die "MACHINES: the $r role is not part of an instance: main's machines serve it" ;;
    esac
    role_machine[$r]="$name"
  done
  machine_roles[$name]="${rs[*]}"
  machine_order+=("$name")
done
[ -n "${role_machine[status]-}" ] || [ -n "$instance" ] || die "MACHINES: the status role must be on a machine (it runs the monitoring)"

has_role() { [[ " ${machine_roles[$1]} " == *" $2 "* ]]; }
role_host() {
  case "$1" in
    seed1) get SEED1_HOST ;; seed2) get SEED2_HOST ;; seed3) get SEED3_HOST ;;
    explorer) get EXPLORER_HOST ;; faucet) get FAUCET_HOST ;; pool) get POOL_HOST ;;
    website) get WEBSITE_HOST ;; status) get STATUS_HOST ;; maker) get MAKER_HOST ;;
  esac
}
machine_host() { local -a rs; read -r -a rs <<< "${machine_roles[$1]}"; role_host "${rs[0]}"; }
machine_has_seed() { has_role "$1" seed1 || has_role "$1" seed2 || has_role "$1" seed3; }
machine_has_node() { machine_has_seed "$1" || has_role "$1" explorer || has_role "$1" faucet || has_role "$1" pool || has_role "$1" maker; }

if [ ${#machines_wanted[@]} -eq 0 ]; then machines_wanted=("${machine_order[@]}"); fi
for m in "${machines_wanted[@]}"; do [ -n "${machine_roles[$m]-}" ] || die "no machine named $m in MACHINES"; done

# --- Values every machine shares. ------------------------------------------------------------------
# Only the known keys reach the environment (the file's keys were checked against them above).
for k in $known_keys; do
  if [ -n "${S[$k]+set}" ]; then export "$k=${S[$k]}"; fi
done
export RPC_PORT="${port_base}32" P2P_PORT="${port_base}33" WALLET_PORT="${port_base}34"
export EXPLORER_PORT="${port_base}35" METRICS_PORT="${port_base}36" FAUCET_PORT="${port_base}37"
export POS_PORT="${port_base}38" POOL_PORT="${port_base}50" POOL_STATS_PORT="${port_base}51"
export POOL_STATS_PROXY_PORT="${port_base}52" MAKER_PORT="${port_base}55"
# What the testnet instance listens on when it shares main's machines (devnet: base 474).
TN_P2P_PORT=47433 TN_METRICS_PORT=47436 TN_POOL_PORT=47450
if [ -n "$(get OPERATOR_CONTACT)" ]; then
  OPERATOR="$(get OPERATOR_NAME) <$(get OPERATOR_CONTACT)>"
else
  OPERATOR="$(get OPERATOR_NAME)"
fi
export OPERATOR
global=""
case "$(get ACME_CA)" in
  # Caddy's own CA (the staging rehearsal); clients get its root by hand, not from the system store.
  internal) global+=$'\tlocal_certs\n\tskip_install_trust\n' ;;
  '') ;;
  https://*) global+=$'\tacme_ca '"$(get ACME_CA)"$'\n' ;;
  *) die "ACME_CA is empty, internal, or an https:// ACME directory" ;;
esac
[ -z "$(get ACME_EMAIL)" ] || global+=$'\temail '"$(get ACME_EMAIL)"$'\n'
export CADDY_GLOBAL="${global%$'\n'}"
# Caddy's admin API: a Unix socket, mode 0600, owned by Caddy's user. Natively in /run/caddy (the unit's
# RuntimeDirectory, systemd/caddy-lataris.conf); in the Docker variant on the container's /tmp (its root
# file system is read-only).
if [ "$target" = native ]; then CADDY_ADMIN='unix//run/caddy/admin.sock|0600'; else CADDY_ADMIN='unix//tmp/caddy-admin.sock|0600'; fi
export CADDY_ADMIN
export MONITOR_SOURCES_SPACED="${mon4[*]} ${mon6[*]}"
# "a, b, c" from a list.
joined() { local IFS=,; local s="$*"; printf '%s' "${s//,/, }"; }
# nft_set ADDRESS…: the body of an nftables address set holding them (nothing when none).
nft_set() { [ $# -eq 0 ] || printf '\t\tflags interval\n\t\telements = { %s }' "$(joined "$@")"; }
NFT_MONITOR4="$(nft_set "${mon4[@]}")" NFT_MONITOR6="$(nft_set "${mon6[@]}")"
NFT_ADMIN4="$(nft_set "${adm4[@]}")" NFT_ADMIN6="$(nft_set "${adm6[@]}")"
if [ $(( ${#adm4[@]} + ${#adm6[@]} )) -gt 0 ]; then
  NFT_SSH_RULES=$'\t\t# SSH, only from ADMIN_SOURCES, rate-limited per source.\n'
  NFT_SSH_RULES+=$'\t\tip saddr @admin4 tcp dport '"$SSH_PORT"$' ct state new jump limit_new\n'
  NFT_SSH_RULES+=$'\t\tip6 saddr @admin6 tcp dport '"$SSH_PORT"' ct state new jump limit_new'
else
  NFT_SSH_RULES=$'\t\t# SSH, from anywhere (ADMIN_SOURCES is empty), rate-limited per source.\n'
  NFT_SSH_RULES+=$'\t\ttcp dport '"$SSH_PORT"' ct state new jump limit_new'
fi
export NFT_MONITOR4 NFT_MONITOR6 NFT_ADMIN4 NFT_ADMIN6 NFT_SSH_RULES
# A reverse proxy in front (above): Caddy's trust, the line each site's reverse_proxy to a service that counts visitors
# gets, the firewall's sets and rules. Empty without one: those template lines are then left out whole (render).
CADDY_TRUST_NOTE="# Caddy is the edge: it trusts no proxy in front of it, so a client's own X-Forwarded-For is replaced
# by the client's address before it reaches the explorer and the faucet, which count their limits by
# it. It writes no access log (no \`log\` directive): only errors reach the journal."
CADDY_EDGE_SERVERS="" EDGE_FORWARDED_FOR="" NFT_EDGE_SETS="" NFT_EDGE_RULES=""
if [ $(( ${#edge4[@]} + ${#edge6[@]} )) -gt 0 ]; then
  CADDY_TRUST_NOTE="# A reverse proxy is in front of the sites (EDGE_PROXY_SOURCES). From its networks alone Caddy believes the
# visitor's address it states in $edge_header (read from the right: the last address not of those networks);
# from anywhere else the connection's own address counts, whatever headers the request carries. Every
# reverse_proxy to a service that counts visitors (the explorer, the wallet service, the faucet, the maker) sets
# X-Forwarded-For to that one address. It writes no access log (no \`log\` directive): only errors reach the journal."
  CADDY_EDGE_SERVERS=$'\t\t# The reverse proxy in front (EDGE_PROXY_SOURCES, EDGE_PROXY_CLIENT_HEADER): the only peers whose word on\n'
  CADDY_EDGE_SERVERS+=$'\t\t# the visitor\'s address Caddy takes ({client_ip}); the remote_ip matcher still sees the peer itself.\n'
  CADDY_EDGE_SERVERS+=$'\t\ttrusted_proxies static '"${edge4[*]}${edge4[*]:+${edge6[*]:+ }}${edge6[*]}"$'\n'
  CADDY_EDGE_SERVERS+=$'\t\tclient_ip_headers '"$edge_header"$'\n\t\ttrusted_proxies_strict'
  EDGE_FORWARDED_FOR='header_up X-Forwarded-For {client_ip}'
  # edge_set NAME TYPE ADDRESS…: an nftables set of the proxy's networks (overlapping ones merged).
  edge_set() {
    local name="$1" type="$2"; shift 2
    printf '\tset %s {\n\t\ttype %s\n' "$name" "$type"
    [ $# -eq 0 ] || printf '\t\tflags interval\n\t\tauto-merge\n\t\telements = { %s }\n' "$(joined "$@")"
    printf '\t}'
  }
  NFT_EDGE_SETS=$'\t# The networks of the reverse proxy in front of the web sites (EDGE_PROXY_SOURCES).\n'
  NFT_EDGE_SETS+="$(edge_set edge4 ipv4_addr "${edge4[@]}")"$'\n'"$(edge_set edge6 ipv6_addr "${edge6[@]}")"
  NFT_EDGE_RULES=$'\t\t# Except from the reverse proxy in front (EDGE_PROXY_SOURCES): its few addresses carry every visitor\'s\n'
  NFT_EDGE_RULES+=$'\t\t# connections, so they are not limited per source. Only 80 and 443, nothing else.\n'
  NFT_EDGE_RULES+=$'\t\tip saddr @edge4 tcp dport { 80, 443 } ct state new accept\n'
  NFT_EDGE_RULES+=$'\t\tip6 saddr @edge6 tcp dport { 80, 443 } ct state new accept\n'
  NFT_EDGE_RULES+=$'\t\tip saddr @edge4 udp dport 443 ct state new accept\n'
  NFT_EDGE_RULES+=$'\t\tip6 saddr @edge6 udp dport 443 ct state new accept'
fi
export CADDY_TRUST_NOTE CADDY_EDGE_SERVERS EDGE_FORWARDED_FOR NFT_EDGE_SETS NFT_EDGE_RULES

# The variables templates may use (envsubst replaces these and nothing else).
VARS=(MACHINE MACHINE_ROLES MACHINE_HOST DOMAIN NETWORK WEBSITE_HOST WWW_HOST EXPLORER_HOST WALLET_HOST
      WALLET_ROOT EXPLORER_WALLET_SETTINGS
      FAUCET_HOST STATUS_HOST POOL_HOST SEED_HOST OPERATOR SSH_PORT ACME_EMAIL CADDY_GLOBAL CADDY_ADMIN
      RPC_PORT P2P_PORT WALLET_PORT EXPLORER_PORT METRICS_PORT FAUCET_PORT POS_PORT POOL_PORT POOL_STATS_PORT
      FAUCET_AMOUNT FAUCET_HOURLY_BUDGET FAUCET_POW_BITS POOL_ADDRESS POOL_FEE_BPS
      ALERT_NO_BLOCK_MINUTES ALERT_MIN_PEERS ALERT_DISK_PERCENT ALERT_FAUCET_MIN_PAYOUTS
      BACKUP_AGE_RECIPIENT BACKUP_KEEP TRUSTED_PROXIES
      WEBSITE_ROOT STATUS_ROOT EXPLORER_UPSTREAM FAUCET_UPSTREAM POOL_STATS_UPSTREAM
      NODE_EXPORTER_UPSTREAM NODE_METRICS_UPSTREAM PROMETHEUS_UPSTREAM ALERTMANAGER_UPSTREAM PROM_CONFIG_DIR
      MONITOR_SOURCES_SPACED METRICS_HANDLES NFT_MONITOR4 NFT_MONITOR6 NFT_ADMIN4 NFT_ADMIN6 NFT_SSH_RULES
      NFT_ROLE_RULES NFT_FORWARD_POLICY FAUCET_ALIASES SEED_REDIR MAKER_PORT MAKER_UPSTREAM MAKER_HOST MAKER_CONFIG_ETH
      MAKER_NAME MAKER_RATE MAKER_LISTEN MAKER_DATA MAKER_PASSPHRASE_FILE MAKER_BITCOIND_RPC MAKER_BITCOIND_CRED
      MAKER_NODE MAKER_NODE_CRED
      NFT_FORWARD_NOTE NODE_P2P_SETTINGS NODE_ADDNODE PROBE_TARGETS PROM_REMOTE_JOBS AM_OPERATOR_CONFIG
      CADDY_TRUST_NOTE CADDY_EDGE_SERVERS EDGE_FORWARDED_FOR NFT_EDGE_SETS NFT_EDGE_RULES)
# shellcheck disable=SC2016 # envsubst's list of names: "${NAME}" literally
shell_format="$(printf '${%s} ' "${VARS[@]}")"
# Optional lines: a template line that is nothing but one of these (and indentation) is left out whole when the
# variable is empty, so a part that is not used renders no trace, not even an empty line.
optional_lines=(CADDY_EDGE_SERVERS EDGE_FORWARDED_FOR NFT_EDGE_SETS NFT_EDGE_RULES)

# render TEMPLATE DEST: fill in TEMPLATE, refusing a ${NAME} the list above does not know.
render() {
  local src="$templates/$1" dest="$2" v drop=(-e '')
  [ -f "$src" ] || die "no template $src"
  mkdir -p "$(dirname "$dest")"
  for v in "${optional_lines[@]}"; do [ -n "${!v}" ] || drop+=(-e "/^[[:space:]]*\\\${$v}\$/d"); done
  sed "${drop[@]}" "$src" | envsubst "$shell_format" > "$dest"
  # The network's own names (below, xf): a testnet instance's comments and paths name its own units and directories.
  xf < "$dest" > "$dest.xf" && mv "$dest.xf" "$dest"
  if grep -nE '\$\{[A-Z_][A-Z0-9_]*\}' "$dest" >&2; then die "$1: a variable above is not in render.sh's list"; fi
}

# --- Names: the plain ones are the kit's; an instance's carry "-testnet". ------------------------------
# xf: the kit's unit files, scripts and system users as this deployment names them: the network's own flag
# (the files say devnet) and, for the testnet sharing main's machines, names of their own, so that nothing
# of main's is touched (units, users, /etc, /var/lib, /var/backups, /srv). check.sh holds the result to
# "no plain name left": every `lataris` in an instance's files is one of the shared programs' or a URL.
xf() {
  local -a e=()
  e+=(-e "s#--network=devnet#--network=$net_flag#g" -e "s#--network devnet#--network $net_flag#g" -e "s#devnet network#$net_flag network#g")
  if [ "$(get NETWORK)" = main ]; then e+=(-e 's#Lataris testnet#Lataris main#g'); fi
  if [ -n "$instance" ]; then
    e+=(-e 's#/etc/lataris\b#/etc/lataris-testnet#g' -e 's#/var/lib/lataris#/var/lib/lataris-testnet#g'
        -e 's#/var/backups/lataris#/var/backups/lataris-testnet#g' -e 's#/srv/lataris\b#/srv/lataris-testnet#g'
        -e 's#/root/lataris-faucet-recovery#/root/lataris-testnet-faucet-recovery#g'
        -e 's#\blataris-(node|explorer|walletd|faucet|miner|pool-payouts|pool|snapshot|region-refresh|region|take-faucet-words|backup-secrets|restore|maker|bitcoind)\b#lataris-testnet-\1#g'
        -e 's#^(User|Group|StateDirectory)=lataris$#\1=lataris-testnet#' -e 's#^u lataris #u lataris-testnet #'
        -e 's#root:lataris([^-A-Za-z0-9_]|$)#root:lataris-testnet\1#g'
        # A value that went through xf before it was put into a template passes here a second time with the
        # file: the name is given once.
        -e 's#lataris-testnet-testnet#lataris-testnet#g')
  fi
  sed -E "${e[@]}"
}
# install_xf SRC DEST MODE: SRC through xf.
install_xf() { mkdir -p "$(dirname "$2")"; xf < "$1" > "$2"; chmod "$3" "$2"; }

# The seeds every node keeps connected, by name: the seed roles this file lists; when it lists none (a testnet
# on servers of its own: the seeds are main's, the same three names), all three.
seed_hosts=()
for s in seed1 seed2 seed3; do [ -z "${role_machine[$s]-}" ] || seed_hosts+=("$(role_host "$s")"); done
if [ ${#seed_hosts[@]} -eq 0 ]; then seed_hosts=("$(get SEED1_HOST)" "$(get SEED2_HOST)" "$(get SEED3_HOST)"); fi

# node_toml MACHINE seed|node DEST: latarisd's settings. Both keep the seeds connected (addnode, by
# name: every name must resolve when the node starts, so the DNS records come first); a seed leaves
# out its own name and listens publicly.
node_toml() {
  local m="$1" variant="$2" dest="$3" peers=() h r own=()
  for r in seed1 seed2 seed3; do
    if has_role "$m" "$r"; then own+=("$(role_host "$r")"); fi
  done
  for h in "${seed_hosts[@]}"; do
    if [ "$variant" = seed ] && [[ " ${own[*]} " == *" $h "* ]]; then continue; fi
    peers+=("\"$h:$P2P_PORT\"")
  done
  if [ -n "$(get EXTRA_ADDNODE)" ]; then
    local extra p
    IFS=',' read -r -a extra <<< "$(get EXTRA_ADDNODE)"
    for p in "${extra[@]}"; do peers+=("\"$p\""); done
  fi
  NODE_ADDNODE="$(joined "${peers[@]}")"; export NODE_ADDNODE
  if [ "$variant" = seed ]; then
    export NODE_P2P_SETTINGS="# A seed: P2P on every IPv4 address, so other nodes can connect (the firewall opens $P2P_PORT).
p2pbind = \"0.0.0.0\"
# 200 inbound and outbound connections in all (the default is 125), with nofile limits to match (the unit's
# LimitNOFILE, the container's ulimit). More capacity comes from relays anyone can run (README, \"Run a
# listening node\"), not from a larger number here until the seed's memory at that number is measured
# (contrib/deploy/staging/seed-memory.sh, 4 GB).
maxconnections = 200
# Compact block filters, which light clients and the web wallet's successors fetch (SPEC [P2P-20]).
blockfilterindex = true"
  else
    export NODE_P2P_SETTINGS="# Not a seed: the node connects out and takes no inbound connection at all. A node that holds a
# service's credentials (explorer, faucet, pool) is not reachable from the internet.
nolisten = true
blockfilterindex = true"
  fi
  # The staging rehearsal (ACME_CA=internal) never looks up the real seeds: on main's parameters it would
  # reach main's real peers once they exist.
  if [ "$(get ACME_CA)" = internal ]; then
    NODE_P2P_SETTINGS+=$'\n# The rehearsal looks up no DNS seed and has no fixed seed (render.sh: ACME_CA=internal).\nnoseeds = true'
    export NODE_P2P_SETTINGS
  fi
  render lataris/node.toml "$dest"
}

# --- One machine. -------------------------------------------------------------------------------------
render_machine() {
  local m="$1" dir="$out/$1" r roles_list h
  roles_list="${machine_roles[$m]}"
  export MACHINE="$m" MACHINE_ROLES="${roles_list// /, }" MACHINE_HOST
  MACHINE_HOST="$(machine_host "$m")"
  rm -rf "$dir"; mkdir -p "$dir"
  tr ' ' '\n' <<< "$roles_list" > "$dir/roles"
  # What provision.sh needs to know about this machine (data, read as KEY=value).
  {
    echo "MACHINE=$m"
    echo "MACHINE_HOST=$MACHINE_HOST"
    echo "TARGET=$target"
    echo "NETWORK=$NETWORK"
    echo "SSH_PORT=$SSH_PORT"
    echo "ADMIN_SOURCES=$(joined "${adm4[@]}" "${adm6[@]}" | tr -d ' ')"
    echo "METRICS=$([ "$monitoring" -gt 0 ] && echo yes || echo no)"
    echo "ACME_CA=$(get ACME_CA)"
    echo "MINER_THREADS=$(get MINER_THREADS)"
    echo "INSTANCE=$instance"
    echo "NET_FLAG=$net_flag"
    echo "MAKER_HOST=$(get MAKER_HOST)"
    echo "MAKER_BITCOIND_URL=$(get MAKER_BITCOIND_URL)"
    echo "MAKER_BITCOIND_SHA256=$(get MAKER_BITCOIND_SHA256)"
    echo "ALERT_SMTP_USER=$(get ALERT_SMTP_USER)"
  } > "$dir/machine.env"

  if has_role "$m" pool; then need POOL_ADDRESS "the pool's payout address, needed by machine $m"; fi
  if has_role "$m" maker && [ "$target" = native ]; then
    need MAKER_BITCOIND_URL "the Bitcoin Core release the demo maker's signet node is installed from, needed by machine $m"
    need MAKER_BITCOIND_SHA256 "its SHA-256, read from Bitcoin Core's signed SHA256SUMS, needed by machine $m"
    [[ "$(get MAKER_BITCOIND_URL)" =~ ^https://[^[:space:]\"]+\.tar\.gz$ ]] || die "MAKER_BITCOIND_URL is an https:// .tar.gz address"
    [[ "$(get MAKER_BITCOIND_SHA256)" =~ ^[0-9a-f]{64}$ ]] || die "MAKER_BITCOIND_SHA256 is 64 lower-case hex digits"
  fi

  # Where things are, by target.
  local node_svc=node
  if machine_has_seed "$m"; then node_svc=seed; fi
  if [ "$target" = native ]; then
    export WEBSITE_ROOT=/srv/lataris/website STATUS_ROOT=/var/lib/lataris-status/public WALLET_ROOT=/srv/lataris/wallet
    # Where the explorer finds the credential it broadcasts with (systemd's LoadCredential) and the country file.
    export EXPLORER_WALLET_SETTINGS="# The wallet service for web wallets (docs/EXPLORER.md): broadcasting with a node credential of role wallet
# (the explorer's own has the role read), and the language hint's country file (lataris-region-refresh.timer).
LTR_EXPLORER_WALLET_API=true
LTR_EXPLORER_WALLET_NODE_COOKIE=/run/credentials/lataris-explorer.service/node-rpc-wallet
LTR_EXPLORER_REGION_DB=/var/lib/lataris-region/country.mmdb"
    export EXPLORER_UPSTREAM="127.0.0.1:$EXPLORER_PORT" FAUCET_UPSTREAM="127.0.0.1:$FAUCET_PORT"
    export POOL_STATS_UPSTREAM="127.0.0.1:$POOL_STATS_PORT" NODE_EXPORTER_UPSTREAM=127.0.0.1:9100
    export NODE_METRICS_UPSTREAM="127.0.0.1:$METRICS_PORT" PROMETHEUS_UPSTREAM=127.0.0.1:9090
    export ALERTMANAGER_UPSTREAM=127.0.0.1:9093 PROM_CONFIG_DIR=/etc/prometheus
    export TRUSTED_PROXIES="127.0.0.1,::1" NFT_FORWARD_POLICY=drop
    export NFT_FORWARD_NOTE="Nothing is routed through this machine."
    if [ -n "$instance" ]; then
      for v in WEBSITE_ROOT STATUS_ROOT WALLET_ROOT EXPLORER_WALLET_SETTINGS; do
        export "$v=$(xf <<< "${!v}")"
      done
    fi
  else
    export WEBSITE_ROOT=/srv/website STATUS_ROOT=/srv/status WALLET_ROOT=/srv/wallet
    export EXPLORER_WALLET_SETTINGS="# The wallet service for web wallets (docs/EXPLORER.md): broadcasting with a node credential of role wallet
# (the explorer's own has the role read), and the language hint's country file (the region-refresh container).
LTR_EXPLORER_WALLET_API=true
LTR_EXPLORER_WALLET_NODE_COOKIE=/run/secrets/node-rpc-wallet
LTR_EXPLORER_REGION_DB=/region/country.mmdb"
    export EXPLORER_UPSTREAM="explorer:$EXPLORER_PORT" FAUCET_UPSTREAM="faucet:$FAUCET_PORT"
    # The pool-stats relay shares the pool's network namespace (roles.compose.yml), so it has no name of
    # its own on the network: its port is reached under the pool's name.
    export POOL_STATS_UPSTREAM="pool:$POOL_STATS_PROXY_PORT" NODE_EXPORTER_UPSTREAM=node-exporter:9100
    # A node's metrics through its relay (seed-metrics, node-metrics): the node itself is on the back
    # network only, which Caddy and Prometheus are not on, so they never reach its RPC port.
    export NODE_METRICS_UPSTREAM="$node_svc-metrics:$METRICS_PORT" PROMETHEUS_UPSTREAM=localhost:9090
    export ALERTMANAGER_UPSTREAM=alertmanager:9093 PROM_CONFIG_DIR=/etc/prometheus
    TRUSTED_PROXIES="$(get DOCKER_CADDY_IP)"; export TRUSTED_PROXIES NFT_FORWARD_POLICY=accept
    export NFT_FORWARD_NOTE="Docker routes to its containers through here and keeps its own rules: not filtered here."
    [ -n "$(get DOCKER_CADDY_IP)" ] || die "DOCKER_CADDY_IP is empty"
  fi
  export MAKER_UPSTREAM="127.0.0.1:$MAKER_PORT"
  [ "$target" = native ] || MAKER_UPSTREAM="maker:$MAKER_PORT"
  export MAKER_UPSTREAM
  FAUCET_ALIASES=""; [ -z "$(get FAUCET_ALIAS_HOST)" ] || FAUCET_ALIASES=", $(get FAUCET_ALIAS_HOST)"
  export FAUCET_ALIASES
  # A seed's own name: a link to the website's page for this network (the testnet's page, or the home page).
  if [ "$(get NETWORK)" = main ]; then SEED_REDIR="https://$(get WEBSITE_HOST)/"; else SEED_REDIR="https://$(get WEBSITE_HOST)/testnet"; fi
  export SEED_REDIR

  # Caddy: the global part, then each role's site, then the metrics site. A testnet instance on main's
  # machines adds its sites to main's Caddy by a file of its own (conf.d), without the global part, the
  # seeds' names (main's) or the metrics site (main's, which serves both nodes' metrics).
  local cf="$dir/etc/caddy/Caddyfile"
  if [ -n "$instance" ]; then
    cf="$dir/etc/caddy/conf.d/lataris-testnet.caddy"; mkdir -p "$(dirname "$cf")"
    printf '# The testnet'"'"'s sites on machine "%s" (roles: %s), rendered by contrib/deploy/render.sh; main'"'"'s Caddyfile imports\n# this directory. Edits made here are overwritten.\n' "$m" "$MACHINE_ROLES" > "$cf"
  else
    render caddy/Caddyfile "$cf"
  fi
  local -a rs; read -r -a rs <<< "$roles_list"
  for r in "${rs[@]}"; do
    case "$r" in
      seed1|seed2|seed3) [ -z "$instance" ] || continue
                         export SEED_HOST; SEED_HOST="$(role_host "$r")"; render caddy/sites/seed.caddy "$dir/site.tmp" ;;
      *) render "caddy/sites/$r.caddy" "$dir/site.tmp" ;;
    esac
    cat "$dir/site.tmp" >> "$cf"; rm -f "$dir/site.tmp"
    # The explorer machine also serves the web wallet: its page, and the wallet service on its own origin.
    if [ "$r" = explorer ]; then
      render caddy/sites/wallet.caddy "$dir/site.tmp"
      cat "$dir/site.tmp" >> "$cf"; rm -f "$dir/site.tmp"
    fi
  done
  if [ -n "$(get EXTRA_CADDY)" ]; then
    [ -f "$here/$(get EXTRA_CADDY)" ] || die "EXTRA_CADDY: no file $here/$(get EXTRA_CADDY)"
    { echo; envsubst "$shell_format" < "$here/$(get EXTRA_CADDY)"; } >> "$cf"
  fi
  if [ -z "$instance" ] && [ "$monitoring" -gt 0 ] && ! has_role "$m" status; then
    METRICS_HANDLES=""
    if machine_has_node "$m"; then
      METRICS_HANDLES+=$'\t\thandle /latarisd {\n\t\t\trewrite * /metrics\n\t\t\treverse_proxy '"$NODE_METRICS_UPSTREAM"$'\n\t\t}\n'
    fi
    if [ "$alongside" = yes ] && machine_has_seed "$m"; then
      METRICS_HANDLES+=$'\t\thandle /latarisd-testnet {\n\t\t\trewrite * /metrics\n\t\t\treverse_proxy 127.0.0.1:'"$TN_METRICS_PORT"$'\n\t\t}\n'
    fi
    if has_role "$m" pool; then
      METRICS_HANDLES+=$'\t\thandle /pool {\n\t\t\trewrite * /metrics\n\t\t\treverse_proxy '"$POOL_STATS_UPSTREAM"$' {\n\t\t\t\theader_up Host localhost\n\t\t\t}\n\t\t}\n'
    fi
    export METRICS_HANDLES="${METRICS_HANDLES%$'\n'}"
    render caddy/sites/metrics.caddy "$dir/site.tmp"
    cat "$dir/site.tmp" >> "$cf"; rm -f "$dir/site.tmp"
  fi
  # Main's Caddy reads the testnet instance's sites, when there are any (provision.sh keeps the directory).
  if [ -z "$instance" ] && [ "$target" = native ]; then
    printf '\n# The testnet'"'"'s sites, when it shares this machine (contrib/deploy/README.md, "Both networks on the same machines").\nimport /etc/caddy/conf.d/*.caddy\n' >> "$cf"
  fi

  # Firewall: SSH, Caddy and metrics for all; P2P on seeds; the pool's miner port.
  # A testnet instance has no firewall of its own: main's opens its ports (TESTNET_ALONGSIDE=yes there).
  if [ -z "$instance" ]; then
    local rules=""
    if machine_has_seed "$m"; then
      rules+=$'\t\t# P2P for every node of this network (latarisd listens publicly on seeds only).\n\t\ttcp dport '"$P2P_PORT"$' ct state new jump limit_new\n'
      if [ "$alongside" = yes ]; then
        rules+=$'\t\t# The testnet node on the same machine (INSTANCE=testnet).\n\t\ttcp dport '"$TN_P2P_PORT"$' ct state new jump limit_new\n'
      fi
    fi
    if has_role "$m" pool; then
      rules+=$'\t\t# The pool protocol for miners: plain TCP, no TLS (docs/POOL.md §10).\n\t\ttcp dport '"$POOL_PORT"$' ct state new jump limit_new\n'
      if [ "$alongside" = yes ]; then
        rules+=$'\t\t# The testnet pool on the same machine.\n\t\ttcp dport '"$TN_POOL_PORT"$' ct state new jump limit_new\n'
      fi
    fi
    [ -n "$rules" ] || rules=$'\t\t# (no port of its own)\n'
    export NFT_ROLE_RULES="${rules%$'\n'}"
    render nftables.conf "$dir/etc/nftables.conf"
  fi

  # latarisd, where a role needs a node. Natively a machine runs one node: a seed's if it has a seed
  # role. The Docker variant runs the seed and the services' node as two containers, each with its own.
  if machine_has_node "$m"; then
    if [ "$target" = native ]; then
      if machine_has_seed "$m"; then node_toml "$m" seed "$dir/etc/lataris/lataris.toml"
      else node_toml "$m" node "$dir/etc/lataris/lataris.toml"; fi
    else
      if machine_has_seed "$m"; then node_toml "$m" seed "$dir/etc/lataris/seed.toml"; fi
      if has_role "$m" explorer || has_role "$m" faucet || has_role "$m" pool; then
        node_toml "$m" node "$dir/etc/lataris/lataris.toml"
      fi
    fi
    render lataris/backup.env "$dir/etc/lataris/backup.env"
  fi
  if has_role "$m" explorer; then render lataris/explorer.env "$dir/etc/lataris/explorer.env"; fi
  if has_role "$m" faucet; then render lataris/faucet.env "$dir/etc/lataris/faucet.env"; fi
  if has_role "$m" pool; then render lataris/pool.env "$dir/etc/lataris/pool.env"; fi
  if has_role "$m" maker; then render_maker "$m" "$dir"; fi
  if [ "$target" = native ]; then render_native_files "$dir"; fi

  if has_role "$m" status; then render_status "$m" "$dir"; fi

  if [ "$target" = docker ]; then
    local profiles=() pr
    for r in "${rs[@]}"; do
      case "$r" in seed1|seed2|seed3) pr=seed ;; *) pr="$r" ;; esac
      [[ " ${profiles[*]} " == *" $pr "* ]] || profiles+=("$pr")
    done
    if has_role "$m" faucet && [ "$(get MINER_THREADS)" != 0 ]; then profiles+=(miner); fi
    {
      echo "# docker compose --env-file <this file> -f contrib/deploy/roles.compose.yml up -d   (machine $m)"
      echo "COMPOSE_PROJECT_NAME=$compose_project"
      echo "COMPOSE_PROFILES=$(IFS=,; echo "${profiles[*]}")"
      echo "LTR_RENDERED=$(cd "$dir" && pwd)"
      echo "LTR_SECRETS_DIR=$(get DOCKER_SECRETS_DIR)"
      # The web wallet's build: main's core and page, or the testnet's (Dockerfile, WALLET_NETWORK).
      echo "WALLET_NETWORK=$([ "$(get NETWORK)" = main ] && echo main || echo testnet)"
      for k in NETWORK RPC_PORT P2P_PORT WALLET_PORT EXPLORER_PORT METRICS_PORT FAUCET_PORT POS_PORT POOL_PORT \
               POOL_STATS_PORT POOL_STATS_PROXY_PORT DOCKER_SUBNET DOCKER_CADDY_IP WEBSITE_HOST WWW_HOST \
               EXPLORER_HOST FAUCET_HOST STATUS_HOST POOL_HOST POOL_FEE_BPS MINER_THREADS; do
        echo "$k=${!k-}"
      done
    } > "$dir/compose.env"
  fi
  echo "rendered $m ($target): ${MACHINE_ROLES} -> $dir"
}

# render_maker MACHINE DIR: the demo maker's settings (docs/MAKER.md). Testnet and regtest only.
render_maker() {
  local m="$1" dir="$2" eth="" rpc=() u list
  [ "$(get NETWORK)" != main ] || die "the demo maker is testnet-only"
  if [ "$target" = docker ] && [ "$(get NETWORK)" != regtest ]; then
    die "the demo maker's Docker form is the staging rehearsal's (regtest); a real one runs natively"
  fi
  export MAKER_NAME="Lataris demo maker" MAKER_RATE; MAKER_RATE="$(get MAKER_RATE_SATS_PER_LTR)"; MAKER_RATE="${MAKER_RATE:-1000}"
  [[ "$MAKER_RATE" =~ ^[1-9][0-9]*$ ]] || die "MAKER_RATE_SATS_PER_LTR is a whole number of satoshis per LTR"
  if [ "$target" = native ]; then
    # Credentials systemd hands the unit (LoadCredential, lataris-maker.service); the Bitcoin node on signet.
    export MAKER_LISTEN="127.0.0.1:$MAKER_PORT" MAKER_DATA=/var/lib/lataris-maker MAKER_NODE=127.0.0.1
    export MAKER_PASSPHRASE_FILE=/run/credentials/lataris-maker.service/passphrase
    export MAKER_BITCOIND_RPC=http://127.0.0.1:38332 MAKER_BITCOIND_CRED=/run/credentials/lataris-maker.service/bitcoind-rpc
    export MAKER_NODE_CRED=/run/credentials/lataris-maker.service/node-rpc
    if [ -n "$instance" ]; then
      for u in MAKER_DATA MAKER_PASSPHRASE_FILE MAKER_BITCOIND_CRED MAKER_NODE_CRED; do export "$u=$(xf <<< "${!u}")"; done
    fi
  else
    # ltr-maker takes plain HTTP on loopback only: the rehearsal's relay (staging/compose.yml, maker-loopback)
    # forwards both nodes' RPC ports there.
    export MAKER_LISTEN="0.0.0.0:$MAKER_PORT" MAKER_DATA=/data MAKER_NODE=127.0.0.1
    export MAKER_PASSPHRASE_FILE=/run/secrets/maker-passphrase MAKER_BITCOIND_RPC=http://127.0.0.1:18443
    export MAKER_BITCOIND_CRED=/btc/regtest/.cookie MAKER_NODE_CRED=/run/secrets/node-rpc
  fi
  if [ -n "$(get MAKER_SWAPLOCK_ADDRESS)" ]; then
    # The Ethereum side: Sepolia, through independent public operators that must agree, and the SwapLock the
    # release pins (crates/ltr-swap/src/eth/release.rs). Without an address the Ethereum pairs stay closed.
    [ "$(get NETWORK)" = devnet ] || die "MAKER_SWAPLOCK_ADDRESS: the Ethereum side runs on Sepolia, with the testnet"
    [[ "$(get MAKER_SWAPLOCK_ADDRESS)" =~ ^0x[0-9a-fA-F]{40}$ ]] || die "MAKER_SWAPLOCK_ADDRESS is 0x and 40 hex digits"
    [[ "$(get MAKER_SWAPLOCK_CODE_HASH)" =~ ^0x[0-9a-f]{64}$ ]] || die "MAKER_SWAPLOCK_CODE_HASH is 0x and 64 lower-case hex digits"
    [[ "$(get MAKER_SWAPLOCK_FROM_BLOCK)" =~ ^[1-9][0-9]*$ ]] || die "MAKER_SWAPLOCK_FROM_BLOCK is the deployment's block (the deploy script prints it)"
    IFS=',' read -r -a list <<< "$(get MAKER_ETH_RPC)"
    [ ${#list[@]} -ge 2 ] || die "MAKER_ETH_RPC: at least two independent Sepolia operators, comma-separated"
    for u in "${list[@]}"; do [[ "$u" =~ ^https://[^[:space:]\"]+$ ]] || die "MAKER_ETH_RPC: $u is not an https:// address"; rpc+=("\"$u\""); done
    eth="
[ethereum]
rpc = [$(joined "${rpc[@]}")]
chain_id = 11155111
contract = \"$(get MAKER_SWAPLOCK_ADDRESS)\"
code_hash = \"$(get MAKER_SWAPLOCK_CODE_HASH)\"
usdc = \"0x1c7D4B196Cb0C7B01d743Fbc6116a902379C7238\"
from_block = $(get MAKER_SWAPLOCK_FROM_BLOCK)

[evm_pair.sell_ltr_for_eth]
rate_source = \"fixed:1000000000000000\"
spread_bps = 100
min = \"100000000\"
max = \"10000000000\"

[evm_pair.sell_eth_for_ltr]
rate_source = \"fixed:1000000000000000\"
spread_bps = 100
min = \"1000000000000000\"
max = \"1000000000000000000\"

[evm_pair.sell_ltr_for_usdc]
rate_source = \"fixed:250000\"
spread_bps = 100
min = \"100000000\"
max = \"10000000000\"

[evm_pair.sell_usdc_for_ltr]
rate_source = \"fixed:250000\"
spread_bps = 100
min = \"1000000\"
max = \"1000000000\"

[evm_risk]
max_locked_eth = \"2000000000000000000\"
max_locked_usdc = \"10000000000\"
daily_cap_eth = \"5000000000000000000\"
daily_cap_usdc = \"50000000000\"
eth_gas_reserve = \"50000000000000000\""
  fi
  export MAKER_CONFIG_ETH="$eth"
  render lataris/maker.toml "$dir/etc/lataris/maker.toml"
}

# render_native_files DIR: the kit's units, system users and scripts as this deployment names them (xf),
# in the tree provision.sh installs from.
render_native_files() {
  local dir="$1" f n sysu="lataris${instance:+-$instance}.conf"
  for f in "$here"/systemd/lataris-*.service "$here"/systemd/lataris-*.timer; do
    # Main has no faucet, miner or maker: their units are not rendered.
    if [ "$(get NETWORK)" = main ]; then case "$f" in */lataris-faucet.* | */lataris-walletd.* | */lataris-miner.* | */lataris-maker.* | */lataris-bitcoind.*) continue ;; esac; fi
    n="$(basename "$f" | xf)"
    install_xf "$f" "$dir/etc/systemd/system/$n" 0644
  done
  # The maker's and its Bitcoin node's users exist on the testnet only.
  if [ "$(get NETWORK)" = main ]; then grep -vE '^u lataris-(maker|bitcoind|faucet) ' "$here/systemd/lataris.sysusers.conf" > "$dir/sysusers.tmp"
  else cp "$here/systemd/lataris.sysusers.conf" "$dir/sysusers.tmp"; fi
  # The status page's and the region hint's users are main's (the instance has no status role).
  if [ -n "$instance" ]; then grep -v '^u lataris-status ' "$dir/sysusers.tmp" > "$dir/sysusers.tmp2"; mv "$dir/sysusers.tmp2" "$dir/sysusers.tmp"; fi
  install_xf "$dir/sysusers.tmp" "$dir/etc/sysusers.d/$sysu" 0644; rm -f "$dir/sysusers.tmp"
  local scripts=(backup/snapshot.sh:lataris-snapshot backup/restore.sh:lataris-restore region/region-refresh.sh:lataris-region-refresh)
  [ "$(get NETWORK)" = main ] || scripts+=(backup/secrets.sh:lataris-backup-secrets take-faucet-words.sh:lataris-take-faucet-words)
  for f in "${scripts[@]}"; do
    n="$(printf '%s' "${f#*:}" | xf)"
    install_xf "$here/${f%%:*}" "$dir/usr/local/sbin/$n" 0755
  done
}

# The status machine: the probe's targets, Prometheus' jobs, Alertmanager.
render_status() {
  local m="$1" dir="$2" targets=() r h jobs="" om oh node_targets="" lat_targets="" pool_targets=""
  for r in website explorer faucet maker pool seed1 seed2 seed3; do
    [ -n "${role_machine[$r]-}" ] || continue
    h="$(role_host "$r")"
    case "$r" in
      website) targets+=("{\"name\": \"Website\", \"kind\": \"http\", \"url\": \"https://$h/\"}") ;;
      explorer) targets+=("{\"name\": \"Explorer\", \"kind\": \"explorer\", \"url\": \"https://$h\"}"); targets+=("{\"name\": \"Web wallet\", \"kind\": \"http\", \"url\": \"https://$(get WALLET_HOST)/\"}") ;;
      faucet) targets+=("{\"name\": \"Faucet\", \"kind\": \"faucet\", \"url\": \"https://$h\"}") ;;
      maker) targets+=("{\"name\": \"Swap maker\", \"kind\": \"http\", \"url\": \"https://$h/v1/info\"}") ;;
      pool) targets+=("{\"name\": \"Mining pool\", \"kind\": \"pool\", \"url\": \"https://$h\"}") ;;
      seed*) targets+=("{\"name\": \"Seed node ${r#seed}\", \"kind\": \"tcp\", \"url\": \"tcp://$h:$P2P_PORT\"}") ;;
    esac
  done
  export PROBE_TARGETS; PROBE_TARGETS="$(printf '    %s,\n' "${targets[@]}")"
  PROBE_TARGETS="${PROBE_TARGETS%,}"
  render status/status-probe.json "$dir/etc/lataris/status-probe.json"

  for om in "${machine_order[@]}"; do
    [ "$om" != "$m" ] || continue
    oh="$(machine_host "$om")"
    node_targets+="      - targets: [\"$oh:9443\"]
        labels: { machine: \"$om\" }
"
    if machine_has_node "$om"; then lat_targets+="      - targets: [\"$oh:9443\"]
        labels: { machine: \"$om\" }
"; fi
    if has_role "$om" pool; then pool_targets+="      - targets: [\"$oh:9443\"]
        labels: { machine: \"$om\" }
"; fi
  done
  local tn_targets=""
  for om in "${machine_order[@]}"; do
    if [ "$om" = "$m" ] || [ "$alongside" != yes ] || ! machine_has_seed "$om"; then continue; fi
    tn_targets+="      - targets: [\"$(machine_host "$om"):9443\"]
        labels: { machine: \"$om\", network: \"testnet\" }
"
  done
  local auth="    scheme: https
    basic_auth:
      username: prometheus
      password_file: /etc/prometheus/lataris-metrics.password"
  if [ "$(get ACME_CA)" = internal ]; then
    auth+="
    tls_config:
      ca_file: /etc/prometheus/lataris-ca.crt"
  fi
  if [ "$monitoring" -gt 0 ]; then
    [ -z "$node_targets" ] || jobs+="
  # The other machines, through their Caddy metrics sites.
  - job_name: node-remote
    metrics_path: /node
$auth
    static_configs:
${node_targets%$'\n'}
"
    [ -z "$lat_targets" ] || jobs+="
  - job_name: latarisd
    metrics_path: /latarisd
$auth
    static_configs:
${lat_targets%$'\n'}
"
    [ -z "$tn_targets" ] || jobs+="
  # The testnet's nodes on main's seed machines (TESTNET_ALONGSIDE=yes).
  - job_name: latarisd-testnet
    metrics_path: /latarisd-testnet
$auth
    static_configs:
${tn_targets%$'\n'}
"
    [ -z "$pool_targets" ] || jobs+="
  - job_name: pool
    metrics_path: /pool
$auth
    static_configs:
${pool_targets%$'\n'}
"
  else
    jobs="
  # MONITOR_SOURCES is empty in site.env: the other machines serve no metrics, so none are scraped."
  fi
  if machine_has_node "$m"; then
    jobs+="
  # This machine's own node.
  - job_name: latarisd-local
    static_configs:
      - targets: [\"$NODE_METRICS_UPSTREAM\"]
        labels: { machine: \"$m\" }"
  fi
  if [ "$alongside" = yes ] && machine_has_seed "$m"; then
    jobs+="
  - job_name: latarisd-testnet-local
    static_configs:
      - targets: [\"127.0.0.1:$TN_METRICS_PORT\"]
        labels: { machine: \"$m\", network: \"testnet\" }"
  fi
  export PROM_REMOTE_JOBS="${jobs%$'\n'}"
  render prometheus/prometheus.yml "$dir/etc/prometheus/prometheus.yml"
  render prometheus/lataris.rules.yml "$dir/etc/prometheus/rules/lataris.rules.yml"

  if [ -n "$(get ALERT_EMAIL_TO)" ]; then
    need ALERT_EMAIL_FROM "needed with ALERT_EMAIL_TO"; need ALERT_SMTP_HOST "needed with ALERT_EMAIL_TO"
    AM_OPERATOR_CONFIG="    email_configs:
      - to: \"$(get ALERT_EMAIL_TO)\"
        from: \"$(get ALERT_EMAIL_FROM)\"
        smarthost: \"$(get ALERT_SMTP_HOST)\"
        require_tls: true
        send_resolved: true"
    if [ -n "$(get ALERT_SMTP_USER)" ]; then
      AM_OPERATOR_CONFIG+="
        auth_username: \"$(get ALERT_SMTP_USER)\"
        auth_password: \"@SMTP_PASSWORD@\""
    fi
  else
    AM_OPERATOR_CONFIG="    # ALERT_EMAIL_TO is empty in site.env: no notifications are sent."
    echo "render.sh: WARNING: ALERT_EMAIL_TO is empty: the alerts of $m reach nobody. Set it, or watch the public status from outside (.github/workflows/uptime.yml)" >&2
  fi
  export AM_OPERATOR_CONFIG
  render prometheus/alertmanager.yml "$dir/etc/prometheus/alertmanager.yml"
}

mkdir -p "$out"
for m in "${machines_wanted[@]}"; do render_machine "$m"; done
