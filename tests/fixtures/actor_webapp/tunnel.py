# Carries plain connections to a TLS server: PORT CA. Prints its own port, so
# that a client without TLS can talk to the server.
import asyncio, ssl, sys


async def carry(reader, writer):
    try:
        while data := await reader.read(65536):
            writer.write(data)
            await writer.drain()
    except OSError:
        pass
    # With close_notify towards the server.
    writer.close()


async def accept(reader, writer):
    context = ssl.create_default_context(cafile=sys.argv[2])
    try:
        there = await asyncio.open_connection("127.0.0.1", int(sys.argv[1]), ssl=context, server_hostname="localhost")
    except OSError:
        writer.close()
        return
    await asyncio.gather(carry(reader, there[1]), carry(there[0], writer))


async def main():
    server = await asyncio.start_server(accept, "127.0.0.1", 0)
    print(server.sockets[0].getsockname()[1], flush=True)
    await server.serve_forever()


asyncio.run(main())
