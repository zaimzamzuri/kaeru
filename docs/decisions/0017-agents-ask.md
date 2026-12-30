# 17. An agent asks, and the user says yes

**Decided on 2026-12-31.**

Programs with an AI in them are good at saying which files belong where. They are not to be trusted with doing it: they misread, and somebody can talk them into things with a text that they come across. So an agent never does anything with Kaeru. It asks.

**Off, and then only what was chosen.** Nobody is answered before the user switches it on. Then an agent knows the folders that were chosen for it and nothing else: *look and copy from there*, or *also ask to put something there*. A whole drive with Windows on it, or everything of a user, cannot be chosen. Neither can the place where Kaeru keeps its keys. Copies and backups outside of these folders are counted, and not named.

**Looking is answered at once.** Names, sizes, times, drives and their health, how far a copy is, checksums, two folders compared, duplicates. None of it changes anything, and none of it shows what is in a file.

**Everything else waits for a yes.** The window shows the whole request: what, from where, where to, and what could be lost by it. The key that is ready there is *No*, because somebody may be typing at that moment. What is done after the yes is what was shown. If anything has changed in between, nothing is done. A request that nobody answers is over after ten minutes, and after three times *No* nobody is heard for a while.

**An agent cannot say yes to itself.** There is no tool for it, and the command line says yes only for somebody at a keyboard.

**What nobody can ask for:** what is in the clipboard or in a vault, passwords and recovery keys, settings, letting in devices, restoring over what is there, ending programs, removing drives, and deleting anything. These are not refused. They do not exist there.

**No port.** The agent starts `kaeru mcp` as a program of its own on this computer. Nothing listens to the network.

**Both protocols.** The Model Context Protocol changed in July 2026: every message says everything now, and the greeting is gone. Most agents still greet. Kaeru understands both.

**Twice is once.** A connection can break after the question and before the answer. With a `key` of its own an agent can ask again, and gets the first answer instead of a second copy.

**It is written down.** Who asked for what, when, and how it came out, also what was turned away. The name is the one that the agent gives itself. Nobody can prove it, and the window says so.
