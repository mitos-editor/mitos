# Find a plugin

Run `ms --health --summary` and look for **plugin API**. The v0.1.0
releases of these plugins work with API 0.1. For API 0.2, download the
`plugin` artifact from a successful GitHub Actions run for the 0.2 build.
Unzip it and run the install command below from that directory.

Both plugins run external tools. Only install code you trust and try it
in a [trusted workspace](./workspace-trust.md). If Mitos is open, run
`:plugin-reload` after installing.

## GitHub issues and pull requests

Install the [GitHub CLI](https://cli.github.com/) and sign in with
`gh auth login`. Download the [GitHub plugin](https://github.com/mitos-editor/github.ms/pull/3)
from its [CI runs](https://github.com/mitos-editor/github.ms/actions/workflows/ci.yml).

```sh
ms --install-plugin github.tar.gz
```

Open a saved file and run `:github.issues mitos-editor/mitos`. Type to
search and press Enter to open a result in your browser. To browse pull
requests in the current repository, run `:github.pull-requests`.

## Go tests

Install [Go](https://go.dev/dl/). Download the [Go plugin](https://github.com/mitos-editor/go.ms/pull/3)
from its [CI runs](https://github.com/mitos-editor/go.ms/actions/workflows/ci.yml).

```sh
ms --install-plugin go.tar.gz
```

Save a Go file and run `:go.test` to test its package. To run one test,
place the cursor inside a test function in a `_test.go` file and run
`:go.test-nearest`. You can also choose a test from the code actions menu.
