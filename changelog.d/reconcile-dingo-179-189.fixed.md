Reconciled Huntsman-Dingo PRs #179-#189: WiGLE acquisition now pins the opened
source identity (device/inode) before and after preservation so a same-size
path replacement is rejected; evidence corroboration trims origin IDs so
padded mirrors cannot inflate verified counts and blank fields are rejected;
the Web UI bounds stalled API/export requests with an abort timeout and adds
visible keyboard focus. Responsive shell, stale-response guards and
preserve-last-loaded behaviour were already present locally.
