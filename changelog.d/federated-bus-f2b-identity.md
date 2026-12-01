kind: fixed

A member of the library can no longer act as another member. Over TLS, a node's vault id is bound to the certificate the library pins for it: an exchange, an object request or a bus link that claims another member's vault id is refused with a plain reason (`identity`). A write relayed through another node keeps its original writer and is taken only if that writer is a current member and the relaying node holds it.
