kind: internal

The node package smoke test (`packaging/node/smoke-package.sh`) no longer stops without a word while the node has not yet created its library root; on any unexpected exit it says the line and shows what the node printed. It starts the node with `setpriv`, so it checks the node's own exit status after SIGTERM rather than runuser's, and it waits 90 s for the import, past the node's 30 s settle.
