# Static HTTP server for a fixture service: `python3 web.py PORT` serves the folder it runs in.
import http.server, socketserver, sys

class Server(http.server.ThreadingHTTPServer):
    server_bind = socketserver.TCPServer.server_bind

http.server.test(
    HandlerClass=http.server.SimpleHTTPRequestHandler,
    ServerClass=Server,
    port=int(sys.argv[1]),
    bind='127.0.0.1',
)
