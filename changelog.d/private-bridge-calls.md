kind: security

An agent's bridge call running a private command (a folder, a file, an account) no longer leaves that command's arguments in the journal agents and bug reports read: the call's own entry loses them, as the command's dispatch already did.
