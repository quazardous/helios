kind: fixed
release: minor

The desktop now exchanges with its paired nodes every 30 s, as `helios-node` does, instead of only once at pairing. A NAS's new photos come in, their thumbnails are fetched and shown in the Library without a restart, and the duplicate folder left by photos published before the NAS's volume scan goes. A busy machine skips exchanges for at most 5 minutes in a row, on the desktop and the NAS alike. The quit stops the exchanges within its deadlines.
