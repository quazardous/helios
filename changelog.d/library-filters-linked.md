kind: changed

The Library's Explore tree and Filters panel are two panels linked over the bus: Explore sets the scope, the Filters narrow the photos within it, and each node of the tree counts its photos after the filters ("2 of 3"). Agents set and drop the filters with `library.filter.set` and `library.filter.clear`, as a click does, and follow `helios.library.scope` and `helios.library.filters`. Each panel works alone: with Explore closed the Filters filter the whole library, and with the Filters closed Explore shows the filters still in force as a chip that drops them.
