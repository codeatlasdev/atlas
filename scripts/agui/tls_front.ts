// A TLS reverse proxy in front of hostd's AG-UI endpoint: the way an app on another host reaches it (the endpoint itself
// speaks plain HTTP and stays on this computer). It terminates TLS and streams the request and the SSE answer through.
// A real deployment uses nginx, Caddy or a cloud load balancer; this one exists so a test can prove the path end to end
// (crates/atlas-host/src/crew/tests/agui_end_users.rs, `an_app_on_another_host_reaches_its_end_users_through_a_tls_front`).
//
//   bun scripts/agui/tls_front.ts <upstream host:port> <cert.pem> <key.pem>   # prints "PORT <n>" once it listens
import { readFileSync } from "node:fs";

const [upstream, cert, key] = process.argv.slice(2);

const server = Bun.serve({
	hostname: "127.0.0.1",
	port: 0,
	idleTimeout: 60,
	tls: { cert: readFileSync(cert), key: readFileSync(key) },
	fetch(req) {
		const url = new URL(req.url);
		return fetch(`http://${upstream}${url.pathname}${url.search}`, {
			method: req.method,
			headers: req.headers,
			body: req.body,
			redirect: "manual",
		});
	},
});
console.log(`PORT ${server.port}`);
