# GitHub pickers for Mitos

Browse issues and pull requests in your repository. Install the [GitHub CLI](https://cli.github.com/),
sign in with `gh auth login`, and make sure `gh` is on `PATH` when Mitos starts.

Add the Rust target with `rustup target add wasm32-unknown-unknown`. In a trusted
GitHub workspace, run `:plugin-dev /path/to/mitos/examples/plugins/github`.
Mitos also needs to trust the plugin source. For a permanent install, see the
[packaging guide](https://mitos.computer/docs/writing-plugins.html#share-your-plugin).

- `:github.issues` opens the issues picker.
- `:github.pull-requests` opens the pull request picker.

Both commands accept an optional `OWNER/REPO`, for example `:github.issues neovim/neovim`.
With an empty query the picker shows up to 50 open items. Type to search open and closed
items on GitHub, including results outside that initial list. Use GitHub search terms or
qualifiers such as `label:bug` or `is:closed`. Mitos shows its loading indicator as the
results arrive. Press Enter to open the selected item in your browser.

Rows show their issue or pull request state, and pull requests also show draft
status, the checks GitHub reports for the head commit, and the review decision
when available. The picker uses the editor theme to colour those labels. The
check summary includes optional checks. Open the pull request to see which
checks are required and which reviews still count toward approval.
