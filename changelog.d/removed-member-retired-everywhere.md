kind: fixed

A node removed from the library is now taken out of the library exchange on every node its removal reaches, not only where it was registered by hand: deletions stop waiting for its acknowledgement and are cleaned up. Deletions now wait for every current member of the library, including one that has not written anything yet. An exchange from a removed node is refused with one code, `removed`. A relayed change that is refused is no longer counted as acknowledged.
