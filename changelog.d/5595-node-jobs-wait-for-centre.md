kind: internal

The node jobs tests wait until the jobs centre has heard each awaited job event, with a deadline, instead of running frames as soon as the bus carries it: the host's waker thread hands the event to the centre on its own schedule, so a loaded machine could read the centre before it.
