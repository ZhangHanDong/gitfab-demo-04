#!/usr/bin/env bash
# No optional skips. The checked-out commit must provide the milestone and its tests.
set -euo pipefail
test "$(agent-spec --version)" = 'agent-spec 2.0.0'
git diff --quiet HEAD --
git rev-parse HEAD
cargo test --locked --offline
mkdir -p target/delivery-receipts
for file in milestones/*.md; do
    id=$(basename "$file" .md)
    [[ $id =~ ^[a-z][a-z0-9_-]*$ ]]
    agent-spec verify "$id" --format json | tee "target/delivery-receipts/$id.json"
done
test -s target/delivery-receipts/delivery.json
git diff --quiet HEAD --
git rev-parse HEAD >target/delivery-receipts/commit.txt
