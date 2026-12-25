# ChatGPT → GitHub → physical Termux worker (candidate)

This is a **restricted native worker**, not yet a connected ChatGPT plugin.
ChatGPT can update the canonical repository's `worker/request.sha` via its GitHub
connector. The worker polls that file once a minute and runs only the canonical
`scripts/check-termux-candidate.sh` against the exact requested 40-hex commit.

## One-time device setup

```bash
pkg install -y git curl jq clang rust openssh tmux util-linux
mkdir -p "$HOME/.local/state/huntsman-worker"
tmux new-session -d -s huntsman-worker 'bash "$HOME/Huntsman-Dingo-worker/scripts/chatgpt-termux-worker.sh"'
```

Before starting, create the dedicated worker checkout by cloning the canonical
repository into `$HOME/Huntsman-Dingo-worker`. The worker uses a **separate**
`$HOME/.local/state/huntsman-worker/repository` checkout for validation and
never resets the existing `$HOME/Huntsman-Dingo` project directory.

```bash
git clone https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git "$HOME/Huntsman-Dingo-worker"
tmux new-session -d -s huntsman-worker 'bash "$HOME/Huntsman-Dingo-worker/scripts/chatgpt-termux-worker.sh"'
tmux capture-pane -pt huntsman-worker
```

The worker requires `worker/request.sha` on the **default branch**. The SHA must
identify a commit fetchable from the canonical repository. No arbitrary commands
are accepted from GitHub. It writes immutable-per-run local log directories with
exit code and SHA-256 log hashes. It does not upload device secrets.

## Limits and release acceptance

This does not by itself create a ChatGPT plugin, expose a live remote shell,
upload the receipt to GitHub, or prove native release acceptance. A secure,
authenticated receipt-return channel and a registered ChatGPT plugin are still
required for fully unattended bidirectional operation.

Do not merge unverified source changes as a verified release. The worker
must be started on the physical Android device and its results observed.
