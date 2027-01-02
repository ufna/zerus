#!/usr/bin/env bash
# Linux, from the repository root with client/node_modules installed.
# Only committed source enters the proof. Never start a desktop on a real home.
set -euo pipefail
root=$PWD
revision=$(git rev-parse HEAD)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
test -d client/node_modules
test -x client/node_modules/.bin/vite
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
omit=(
  src/{teams,desktop/teams,approval_log/team,approval_log/team.rs}
  extensions/{tasks/cli,agent-teams}
  src/state/{task_controls,task_controls.rs,repositories/directory/stop_capture.rs}
  crates/{desktop-ledger,desktop-read-policy}/src/{task_controls,task_controls.rs}
  src/state/{team_provider_stop.rs,launch_observation/team.rs,launch_observation/team}
  src/state/{task_bindings.rs,task_delivery.rs,input/task_delivery.rs,task_binding_index.rs,task_reconcile.rs,input/task_refusal,input/task_refusal.rs,archive_catalog/teams,archive_catalog/teams.rs}
  src/extension_tools/{plan.rs,propose.rs}
  src/desktop/{task_controls,task_controls.rs,task_message,task_start_reconcile,task_start_reconcile.rs,operations.rs}
  client/core/src/{teams,tasks.rs,tasks_write.rs} 'client/core/src/task_*'
  'client/core/src/desktop/task_*' 'client/core/src/desktop/team_*' 'client/core/src/operation_recovery/task_*'
  'client/src-tauri/src/task*' 'client/src-tauri/src/team*'
  client/src/{workflowBridge.ts,extensions/workspaceStreams.ts,ui/teams}
  'client/src/extensions/agentTeam*' 'client/src/extensions/task*' 'client/src/extensions/teamHandoff*'
  'client/src/extensions/teamPhases*' 'client/src/store/task*' 'client/src/store/team[!C]*'
  client/src/store/{heldInputs.ts,sessionTasks.ts,reviewQueue.ts,observed-timing.ts,catalogEditor.ts}
  'client/src/store/phase-*' 'client/src/ui/screens/Task*' 'client/src/ui/screens/task*'
  'client/src/ui/screens/Team*' 'client/src/ui/screens/Waiting*'
  client/src/ui/screens/{waiting-requests.ts,ExtensionBoardLink.tsx,settings/Teams.tsx}
  client/src/ui/components/TaskMessageInputsDialog.tsx
  client/src/ui/sessions/{SessionTaskImpact.tsx,ActivityTasks.tsx}
  client/src/ui/styles/{tasks.css,newteam.css,observed-timing.css}
  'client/src/ui/styles/team*.css' 'client/src/ui/styles/phase-*.css'
)
optional=(crates/team-plan crates/mobile-task-edit extensions/tasks/board)
omit+=("${optional[@]/%//src}")
git archive "$revision" -- . "${omit[@]/#/:(top,exclude)}" | tar -xf - -C "$scratch"
cd "$scratch"
for dir in "${optional[@]}"; do
  # Cargo still resolves the path manifests. Any attempt to compile one fails.
  mkdir "$dir/src"
  echo 'compile_error!("unexpected bundled dependency");' > "$dir/src/lib.rs"
done
for file in src/desktop/teams client/core/src/teams client/src-tauri/src/teams client/src/ui/teams client/src/workflowBridge.ts; do
  test ! -e "$file"
done
for manifest in Cargo.toml client/core/Cargo.toml client/src-tauri/Cargo.toml; do
  flags=()
  if [[ "$manifest" == client/src-tauri/* ]]; then flags+=(--features video); fi
  tree=(cargo tree --locked --prefix none --manifest-path "$manifest" -e normal,build)
  "${tree[@]}" "${flags[@]}" > full.tree
  "${tree[@]}" "${flags[@]}" --no-default-features > reduced.tree
  grep -q '^zerus-team-plan ' full.tree
  grep -q '^zerus-tasks-board ' full.tree
  if grep -E '^zerus-(team-plan|mobile-task-edit|tasks-board) ' reduced.tree; then
    echo "Unexpected dependency in $manifest" >&2
    exit 1
  fi
  echo "Verified $manifest"
done

# Use separate binary names so qualification cannot replace normal debug tools.
sed -i '/^\[\[bin\]\]$/{n;s/^name = "hgs"$/name = "hgs-core-qualification"/;}' Cargo.toml
cat >> client/src-tauri/Cargo.toml <<'BIN'

[[bin]]
name = "zerus-desktop-qualification"
path = "src/main.rs"
BIN
ln -s "$root/client/node_modules" client/node_modules
(cd client && ZERUS_BUNDLED_WORKFLOWS=0 npm run build)
test -f client/dist/.zerus-unbundled
cargo rustc --locked --no-default-features --bin hgs-core-qualification -- -C debuginfo=0
cargo build --locked --manifest-path client/src-tauri/Cargo.toml --no-default-features \
  --features live,tauri/custom-protocol --bin zerus-desktop-qualification
# Another main build can replace either installed binary during a batch.
# Snapshot all four inputs before launching any fixture, then check those
# exact bytes again after the last operation.
mkdir -m 700 "$scratch/inputs"
cp --reflink=auto "$CARGO_TARGET_DIR/debug/"{hgs-core-qualification,zerus-desktop-qualification} \
  "$HOME/.local/bin/"{hgs,hgs-tray} "$scratch/inputs/"
core="$scratch/inputs/hgs-core-qualification"
desktop="$scratch/inputs/zerus-desktop-qualification"
full="$scratch/inputs/hgs"
sha256sum "$scratch"/inputs/* | tee "$scratch/inputs.sha256"
python3 -B scripts/extensions/test_qualify_inputs.py
python3 -B scripts/extensions/qualify_inputs.py "$scratch/inputs" "$revision"
"$desktop" --build-info
python3 -B scripts/extensions/qualify_cli.py --hgs "$core"
HGS_TEST_BIN="$full" ZERUS_REDUCED_CLI="$core" \
  python3 -B tests/test_desktop_handover.py -v
if [[ ${ZERUS_TEST_BWRAP:-0} == 1 ]]; then
  # Require both genuine assemblies. Skipped tests cannot qualify a cutover.
  command -v tmux
  command -v bwrap
  export ZERUS_LAB_BWRAP=1
  HGS_TEST_BIN="$full" python3 -B tests/test_provider_migration.py -v 2>&1 | tee "$scratch/migration.log"
  grep -Fq 'Ran 5 tests' "$scratch/migration.log"
  grep -Fxq OK "$scratch/migration.log"
  HGS_TEST_BIN="$core" ZERUS_FIXTURE_TASKS_BIN="$full" \
    python3 -B tests/test_provider_cutover.py -v 2>&1 | tee "$scratch/cutover.log"
  grep -Fq 'Ran 2 tests' "$scratch/cutover.log"
  grep -Fxq OK "$scratch/cutover.log"
  # The independent provider uses the same host contracts after deleting
  # both bundled implementations. Only the fixture seeds a native Tasks row.
  HGS_TEST_BIN="$core" ZERUS_FIXTURE_TASKS_BIN="$full" \
    python3 -B tests/test_whitewh_provider.py -v 2>&1 | tee "$scratch/whitewh.log"
  grep -Fq 'Ran 14 tests' "$scratch/whitewh.log"
  grep -Fxq OK "$scratch/whitewh.log"
  HGS_TEST_BIN="$core" python3 -B tests/scheduler_transfer.py
else
  echo 'Provider cutover not tested. Re-run with ZERUS_TEST_BWRAP=1 on Linux.'
fi
# Kimi's fixed-width terminal fixture must fit the exact path on one row.
# Its private TemporaryDirectory owns and removes the short test home.
(cd tests && TMPDIR=/tmp HGS_TEST_BIN="$core" python3 -B -m unittest test_child_startup.ChildStartup)
for cli in "$core" "$full"; do
  gui="$desktop"
  if [[ "$cli" != "$core" ]]; then gui="$scratch/inputs/hgs-tray"; fi
  python3 -B scripts/extensions/teams_benchmark.py --hgs "$cli" \
    --desktop "$gui" > "$scratch/$(basename "$cli").json"
done
cmp "$scratch/hgs-core-qualification.json" "$scratch/hgs.json"
sha256sum --check "$scratch/inputs.sha256"
echo "The two traces match."
