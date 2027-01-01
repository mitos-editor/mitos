# Search and navigation

[Architecture overview](../architecture.md)

## Workspace search

Workspace text requests live in `view::features::workspace_search`: they capture
open-buffer snapshots and run matching on blocking workers. `search` owns matching
and traversal; `term` chooses streaming or replacement publication and display paths.

`view::features::workspace_changes` tracks editor-owned file batches, document
revisions, root changes, watcher replacement, and polling deadlines. Syntax-symbol
caches and picker file providers select their invalidation policy through this
shared tracker. Each consumer retains its own scheduling, cancellation, cache
replacement, and result publication.

Shared directory traversal lives in `search::Options::walker`. Terminal configuration
adapters supply ignore paths and traversal flags; callers add their own ordering
and type filters. The directory explorer explicitly retains metadata directories
and symlink aliases while limiting traversal to one level.

`search` owns directory traversal, regex matching, unsaved snapshot precedence,
and zero-based line and character-column match records. Callers supply roots,
ignore paths, traversal settings, cancellation, and a result sink. The terminal
owns the search prompt, picker, quicklist conversion, and navigation. Picker
invalidation stops traversal even when a query produces no matches. Buffer text
search and selection transformations remain in `core` and editor commands.

### Workspace syntax symbols

`language::tags` extracts definition kinds, names and text spans without editor
identities. Queries prefer open buffers over disk. The terminal supplies traversal
options and presents symbols in pickers, previews and quicklists.

`view::features::syntax_symbols` owns editor identity, open-buffer results,
workspace refresh policy, and worker scheduling. `syntax-symbols` owns query
compilation, blocking scanning, and parsed-file caching. Its `Index` prepares owned
`Scan` inputs from a loader snapshot, excluded open-file paths, and a `Query`.
Callers run the scan with a result sink and cancellation. The crate does not borrow
an editor or callback destination. Prepared scans retain their
cache generation; refresh installs a new cache that old workers cannot refill.
Stopping a result sink stops the scan across its worker threads.

## Buffer search statistics

`core::search` owns windowed navigation. Its `statistics` module separately counts
canonical full-document matches with a match limit and a caller-supplied stop
predicate. Statistics retain at most the limit plus one proof match and distinguish
exact, capped, and unavailable values; a navigation range need not belong to that
canonical stream.

`view::features::buffer_search` owns compiled query identity and counting requests.
Each `DocumentViewState` owns its cache, last target, and cancellation controller.
Text mutations invalidate every view before observers run; relationship removal
drops its controller. Presentation copies retain cached values without live work.
One editor-owned handler debounces cache misses, limits blocking workers, and
publishes through its explicit callback sender. Queued results validate
cancellation, buffer snapshots, query identity, configuration, and view binding.
The time budget is cooperative between regex calls, including the final EOF check.
`term` supplies search input and formats cached statusline values; rendering never
starts or waits for counting.

## Fuzzy matching

`fuzzy` owns text/path/completion scoring profiles and reusable matcher buffers.
Completion sessions, picker highlights, and word indexes own their matchers;
small-list helpers reuse a thread-local matcher. Provider ranking and asynchronous
picker scheduling remain with their consumers.
