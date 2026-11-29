kind: added

Agents: `helios.library.photos` takes a `query`, a Library search text (`rating>=3 flag:pick`), and lists the photos it selects without touching the user's filter; terms naming people or places need private data, and an agent withheld it is refused. A new setting, Settings › Developer › Agents' private data (`agents.private_without_grant`, off by default), lets every agent read and search private data unmasked whatever its grant.
