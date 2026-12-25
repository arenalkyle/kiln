# SP-12 notes

- `graph_tree::card_pulls` now gives only the newest card per Ticket and pull request; graph tabs use it too.
- `GraphTree` caches graph and rows: code that changes `loaded`, `chosen` or `first` must set `built = None`.
- The area observer only marks the cache stale; it rebuilds when agents or card pulls differ.
