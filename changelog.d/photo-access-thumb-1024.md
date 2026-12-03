kind: added

Opening a photo held only on another node now draws its 1024 px thumbnail first, rendered by the node that holds the original and sent on its own (a few hundred kilobytes instead of the whole original), while the original comes. The node renders it only when asked, never ahead, so a node at rest stays idle.
