"""A TCP relay for the rehearsal: tcp-relay.py [--bind ADDRESS] LISTEN-PORT TARGET-HOST TARGET-PORT [three more …].

In public a seed's P2P port is open to anyone, the status probe included. In the rehearsal the seed sits on
the back network only (nothing on the front network may share a network with a node's RPC), so this relay,
on both networks, stands for the seed's public P2P port.

The demo maker's relay (--bind 127.0.0.1, two ports) holds the maker's network namespace: ltr-maker speaks
plain HTTP to its own nodes on loopback only, and here they are other containers (staging/compose.yml).

It forwards bytes and nothing else. Without --bind it listens on every address.
"""

import asyncio
import sys

args = sys.argv[1:]
BIND = "0.0.0.0"
if args[:1] == ["--bind"]:
    BIND, args = args[1], args[2:]
if not args or len(args) % 3:
    sys.exit(__doc__.splitlines()[0])
FORWARDS = [(int(args[i]), args[i + 1], int(args[i + 2])) for i in range(0, len(args), 3)]


async def pipe(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
    try:
        while data := await reader.read(65536):
            writer.write(data)
            await writer.drain()
    except (ConnectionError, OSError):
        pass
    finally:
        writer.close()


def handler(target_host: str, target_port: int):
    async def handle(client_r: asyncio.StreamReader, client_w: asyncio.StreamWriter) -> None:
        try:
            target_r, target_w = await asyncio.open_connection(target_host, target_port)
        except OSError:
            client_w.close()
            return
        await asyncio.gather(pipe(client_r, target_w), pipe(target_r, client_w))

    return handle


async def main() -> None:
    servers = [await asyncio.start_server(handler(host, port), BIND, listen) for listen, host, port in FORWARDS]
    await asyncio.gather(*(s.serve_forever() for s in servers))


if __name__ == "__main__":
    asyncio.run(main())
