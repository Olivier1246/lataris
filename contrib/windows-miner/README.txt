Lataris miner for Windows: ltr-miner.exe
========================================

What it is
----------
ltr-miner.exe is the CPU miner of Lataris (RandomX-LTR). It makes blocks with the
processor of this computer and, for each block the network accepts, the block reward
goes to the address you give it. It is the program the Linux and macOS desktop apps
carry. The Windows installer does not carry it (see below), so it comes as this file.

Blocks 1 to 4,320 pay no reward. The first reward is in block 4,321, and a reward can
be spent 1,000 blocks after its block. How often a computer finds a block depends on
how much of the network's hash rate it has.

Opened with a double-click
--------------------------
ltr-miner.exe has no window of its own: it runs in a console window. Opened from File
Explorer with a double-click, it shows a short guide in that window. It looks for a
Lataris node running on this computer (the desktop app's, or latarisd.exe's), asks for
the address that receives the rewards, and mines, showing the hash rate and every block
found. Without a running node it says so and goes on by itself once one runs. It
remembers the address: the next time, press Enter to use it again. The window stays open
until you close it, and mining ends with it.

Mining that starts by itself with the computer
----------------------------------------------
Use the Lataris desktop app: press "Start mining" in it once, and it goes on after every
restart until you press "Stop mining". ltr-miner.exe never adds itself to the programs
Windows starts. To have it start with Windows without the app, press Windows+R, type
shell:startup and press Enter, and put two shortcuts in the folder that opens: one to
latarisd.exe, and one to ltr-miner.exe with this added to the end of its Target:

    --address <your address>

It waits for the node by itself. To stop this, delete the shortcuts.

Antivirus programs may flag it
------------------------------
Antivirus programs may flag any CPU miner, this one included, because malware also
uses processors to mine. The file is not code-signed. Windows Security or another
program may remove it, block it, or refuse to start it. This is why the miner is a
file of its own and not part of the Lataris installer.

If Windows Security removed or blocked it and you want to use it: open Windows
Security, then Virus & threat protection, then Protection history, find ltr-miner.exe
and allow it. Then put the file back where you want it (or extract this zip again).
Check the file first, as described next; allow only a file that passes.

Check what you downloaded
-------------------------
1. Download SHA256SUMS and its signature files (SHA256SUMS.<name>.sig) from the same
   release page as this zip. At least two maintainers' signatures must be valid:
   docs/RELEASE.md in the Lataris repository ("Signing") says how to check them with
   ssh-keygen -Y verify and contrib/release-signers, taken from a copy of the
   repository you already trust.
2. Compare the SHA-256 of this zip with its line in the signed SHA256SUMS. In
   PowerShell:

       Get-FileHash .\lataris-miner-<version>-x86_64-pc-windows-gnu.zip

   (SHA256 is the default.) The two must be identical.

The Lataris desktop app checks the file again: it takes only the ltr-miner.exe that
belongs to its own version, and no other file.

Use it with the Lataris desktop app
-----------------------------------
Download the zip of the same version as the app, extract it, and in the app open the
dashboard, the mining card, and press "Choose ltr-miner.exe". Choose the extracted
file. The app copies it into its own folder, mines to a receive address of your
wallet with its own node, and checks the copy again before every start. Mining
starts only when you ask for it.

Use it from the command line
----------------------------
It needs a node of your own (latarisd.exe, from the program zip of the same release,
lataris-<version>-x86_64-pc-windows-gnu.zip) that is running, and an address of your
wallet (the program zip's WINDOWS.txt shows how to get one). Open a Command Prompt or
PowerShell in the folder of ltr-miner.exe and type:

    ltr-miner.exe --address <your address>

Without --datadir the miner looks for the node's cookie in %LOCALAPPDATA%\Lataris, which
is where latarisd.exe keeps its data by default (C:\Users\<you>\AppData\Local\Lataris),
so no other setting is needed. For a node that uses another folder, give the same one:

    ltr-miner.exe --datadir "D:\Lataris" --address <your address>

(The desktop app keeps its data in %LOCALAPPDATA%\Lataris Desktop and runs its own node
on other ports: it does not need this.) Useful options: --threads 2 uses two processor
threads instead of all of them; --mode light uses 256 MiB of memory instead of about
2.1 GB, and is slower. The program stops with Ctrl+C. "ltr-miner.exe --help" lists every
option, including mining for a pool (--pool and --user).

More: docs/MINING.md in the Lataris repository, https://github.com/lataris-network/lataris
