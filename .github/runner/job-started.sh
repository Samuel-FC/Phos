#!/bin/bash
# Runs before every job on Samuel's Mac (ACTIONS_RUNNER_HOOK_JOB_STARTED, set
# by setup.sh; ADR-020). Only this repository's own pushes and pull requests
# run here: a fork's pull request is refused before any of its steps start,
# even if it changes a workflow to ask for this Mac. Fails closed.
#
# This copy is the source; the runner uses ~/actions-runner/hooks/job-started.sh,
# outside the checkout. Run setup.sh again after changing it.
set -euo pipefail

repo=Samuel-FC/ProBS
refuse() {
  echo "::error::Samuel's Mac refuses this job: $1."
  exit 1
}

[ "${GITHUB_REPOSITORY:-}" = "$repo" ] || refuse "repository ${GITHUB_REPOSITORY:-unknown}"
case "${GITHUB_EVENT_NAME:-}" in
  push) ;;
  pull_request)
    head="$(/usr/bin/jq -r '.pull_request.head.repo.full_name // ""' "${GITHUB_EVENT_PATH:?}")"
    [ "$head" = "$repo" ] || refuse "a pull request from ${head:-a deleted fork}"
    ;;
  *) refuse "event ${GITHUB_EVENT_NAME:-unknown}" ;;
esac
echo "Samuel's Mac runs ${GITHUB_WORKFLOW:-?} for $GITHUB_EVENT_NAME on ${GITHUB_REF_NAME:-?}."
