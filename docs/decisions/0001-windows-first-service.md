# 1. Windows first, and the jobs belong to a service

**Decided.** Kaeru is written in Rust and begins with Windows 10 and 11. The jobs run in a program of their own without a window. The window (Tauri, React) and the command line only talk to it.

**Why.** Large copies take hours. They must not depend on a window, and a window should not take memory while nobody looks at it. One place that owns the jobs also means that two programs never work on the same file.

**What follows.** Three programs have to be of the same version. A newer one asks an older service to end and starts its own; every job goes on from its last point. A Windows service that runs before anybody signs in is not needed yet, and would need administrator rights.
