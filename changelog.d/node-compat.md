kind: added

Linked nodes now check they understand each other. A bus point both declare at another major version is not crossed: its entries are refused with a plain reason and logged, and the rest of the link stays up. Storage › Nodes shows an out-of-date or incompatible node as a symbol with the reason in its tooltip, and the Decisions panel asks to update an incompatible node.
