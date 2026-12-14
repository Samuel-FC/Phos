#!/usr/bin/env bash
# Installs, updates or removes the GitHub Actions runner on Samuel's Mac
# (ADR-020, docs/RELEASING.md "Samuel's Mac as a runner").
#
#   .github/runner/setup.sh           install; run again to update the hook and PATH
#   .github/runner/setup.sh --remove  stop and unregister it, delete ~/actions-runner
#
# Needs gh signed in with admin rights on the repository. The runner is a
# login service (LaunchAgent): it runs while Samuel is logged in and takes the
# macOS jobs pick-mac.yml sends it. job-started.sh refuses everything but this
# repository's own pushes and pull requests.
set -euo pipefail

repo=Samuel-FC/ProBS
name=probs-mac
dir="$HOME/actions-runner"
here="$(cd "$(dirname "$0")" && pwd)"

token() { gh api -X POST "repos/$repo/actions/runners/$1" --jq .token; }

if [ "${1:-}" = --remove ]; then
  [ -d "$dir" ] || { echo "No runner in $dir."; exit 0; }
  cd "$dir"
  ./svc.sh stop || true
  ./svc.sh uninstall || true
  ./config.sh remove --token "$(token remove-token)"
  cd "$HOME"
  rm -rf "$dir"
  echo "Runner removed."
  exit 0
fi

# Download, check and register the runner (first time only).
if [ ! -f "$dir/.runner" ]; then
  release="$(gh api repos/actions/runner/releases/latest)"
  version="$(/usr/bin/jq -r '.tag_name | ltrimstr("v")' <<<"$release")"
  file="actions-runner-osx-arm64-$version.tar.gz"
  sum="$(/usr/bin/jq -r .body <<<"$release" |
    sed -n 's/.*<!-- BEGIN SHA osx-arm64 -->\([0-9a-f]\{64\}\)<!-- END SHA osx-arm64 -->.*/\1/p')"
  [ -n "$sum" ] || { echo "error: no checksum for $file in the release notes" >&2; exit 1; }
  mkdir -p "$dir"
  curl -fsSL -o "$dir/$file" "https://github.com/actions/runner/releases/download/v$version/$file"
  (cd "$dir" && echo "$sum  $file" | shasum -a 256 -c -)
  tar -xzf "$dir/$file" -C "$dir"
  rm "$dir/$file"
  (cd "$dir" && ./config.sh --unattended --url "https://github.com/$repo" \
    --token "$(token registration-token)" --name "$name" --labels "$name" --work _work --replace)
fi

# The job-start check, outside the checkout.
mkdir -p "$dir/hooks" "$dir/_work"
install -m 755 "$here/job-started.sh" "$dir/hooks/job-started.sh"

# The service reads .env and .path: add the hook, and a PATH with rustup's
# cargo, Homebrew (gh) and the system tools.
{
  grep -v '^ACTIONS_RUNNER_HOOK_JOB_STARTED=' "$dir/.env" 2>/dev/null || true
  echo "ACTIONS_RUNNER_HOOK_JOB_STARTED=$dir/hooks/job-started.sh"
} > "$dir/.env.new"
mv "$dir/.env.new" "$dir/.env"
echo "$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin" > "$dir/.path"

# Build output is not worth a backup.
tmutil addexclusion "$dir/_work" 2>/dev/null || true

# Start (or restart) the login service.
cd "$dir"
[ -f .service ] || ./svc.sh install
./svc.sh stop >/dev/null 2>&1 || true
./svc.sh start >/dev/null

for _ in $(seq 1 30); do
  status="$(gh api "repos/$repo/actions/runners" --jq ".runners[] | select(.name == \"$name\") | .status")"
  if [ "$status" = online ]; then
    echo "Runner $name is online."
    exit 0
  fi
  sleep 2
done
echo "warning: $name is not online yet; see $dir/_diag" >&2
exit 1
