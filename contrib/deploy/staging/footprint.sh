#!/usr/bin/env bash
# What a running staging rehearsal uses (contrib/deploy/README.md, "One server to start"): each container's memory
# high-water mark since it started (cgroup v2 memory.peak; it counts the page cache the container caused, so it is an
# upper bound), its memory now, and the size of each of the project's volumes. Markdown, for a job summary.
#
#   contrib/deploy/staging/footprint.sh <compose project>     (lataris-staging, lataris-staging-main)
#
# Read it after the smoke test, which exercises every service. Needs docker; reads /sys/fs/cgroup.
set -euo pipefail
project="${1:?name the compose project: lataris-staging or lataris-staging-main}"
f="label=com.docker.compose.project=$project"
mib() { echo $(( ${1:-0} / 1048576 )); }
echo "### $project: memory and disk of each service"
echo
echo "| container | memory high-water (MiB) | memory now (MiB) |"
echo "|---|---:|---:|"
total_peak=0 total_now=0 rows=""
mapfile -t ids < <(docker ps -q --filter "$f")
for id in "${ids[@]}"; do
  full="$(docker inspect -f '{{.Id}}' "$id")"
  name="$(docker inspect -f '{{.Name}}' "$id")"; name="${name#/}"
  peak=0 now=0
  for d in "/sys/fs/cgroup/system.slice/docker-$full.scope" "/sys/fs/cgroup/docker/$full"; do
    if [ -r "$d/memory.current" ]; then
      now="$(cat "$d/memory.current")"; peak="$(cat "$d/memory.peak" 2>/dev/null || echo "$now")"; break
    fi
  done
  total_peak=$(( total_peak + peak )); total_now=$(( total_now + now ))
  rows+="$(printf '| %s | %s | %s |' "$name" "$(mib "$peak")" "$(mib "$now")")"$'\n'
done
printf '%s' "$rows" | sort
echo
echo "Sum of the high-water marks: $(mib "$total_peak") MiB (the containers did not all peak at once); now: $(mib "$total_now") MiB."
echo
echo "| volume | size |"
echo "|---|---:|"
docker system df -v 2>/dev/null | awk -v p="${project}_" '
  /^VOLUME NAME/ { v = 1; next }
  v && NF == 0   { v = 0 }
  v && index($1, p) == 1 { printf "| %s | %s |\n", $1, $NF }'
