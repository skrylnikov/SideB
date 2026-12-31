"""Small loopback-only experiment, no external addresses or persistent index."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from multiprocessing import get_context
import socket
import socketserver
import struct
from time import perf_counter

import numpy as np

from vector_routes import vectors, centers

SHARDS, PEERS, K, PROBES = 32, 4, 10, 4


def owners(bucket):
    return int(bucket % PEERS), int((bucket + 1) % PEERS)


def serve(pipe, shards):
    class Handler(socketserver.StreamRequestHandler):
        def handle(self):
            self.request.settimeout(2)
            payload = self.rfile.read(1+512*4)
            if len(payload) != 2049 or payload[0] not in shards:
                return
            ids, data = shards[payload[0]]
            q = np.frombuffer(payload, dtype="<f4", offset=1)
            scores = data @ q
            for i in np.argsort(-scores)[:K]:
                self.wfile.write(struct.pack("<If", ids[i], scores[i]))

    with socketserver.TCPServer(("127.0.0.1", 0), Handler) as server:
        pipe.send(server.server_address)
        pipe.close()
        server.serve_forever()


def fetch(addresses, bucket, query):
    packet = bytes([bucket]) + query.astype("<f4").tobytes()
    for peer in owners(bucket):
        try:
            with socket.create_connection(addresses[peer], timeout=2) as sock:
                sock.sendall(packet)
                with sock.makefile("rb") as stream:
                    return list(struct.iter_unpack("<If", stream.read(8*K)))
        except OSError:
            continue
    raise RuntimeError("Both replicas unavailable")


def stop(proc):
    if proc.is_alive():
        proc.terminate()
    proc.join(timeout=5)


def run():
    data = vectors()
    shuffled = data[np.random.default_rng(0).permutation(len(data))]
    queries, x = np.split(shuffled, [len(data)//5])
    c = centers(x, SHARDS, np.random.default_rng(0))
    assignment = np.argsort(-(x @ c.T), axis=1)[:, :2]
    targets = np.argsort(-(queries @ c.T), axis=1)[:, :PROBES]
    truth = np.argsort(-(queries @ x.T), axis=1)[:, :K]
    ctx = get_context("spawn")
    addresses, procs, results = [], [], []
    with ExitStack() as stack:
        for i in range(PEERS):
            shards = {}
            for b in range(SHARDS):
                if i in owners(b):
                    ids = np.flatnonzero((assignment == b).any(1))
                    shards[b] = (ids, x[ids])
            recv, send = ctx.Pipe(False)
            proc = ctx.Process(target=serve, args=(send, shards))
            proc.start()
            stack.callback(stop, proc)
            send.close()
            if not recv.poll(15):
                raise RuntimeError("Worker startup failed")
            addresses.append(recv.recv())
            recv.close()
            procs.append(proc)
        pool = stack.enter_context(ThreadPoolExecutor(max_workers=PROBES))
        for mode in ("all", "without-peer-0"):
            if mode != "all":
                stop(procs[0])
            elapsed, output = [], []
            for q, buckets in zip(queries, targets):
                start = perf_counter()
                tasks = [pool.submit(fetch, addresses, b, q) for b in buckets]
                scores = {idx: score for task in tasks for idx, score in task.result()}
                output.append(sorted(scores, key=scores.get, reverse=True)[:K])
                elapsed.append((perf_counter()-start)*1000)
            recall = np.mean([np.isin(row, out) for row,out in zip(truth,output)])
            print(mode, "queries", len(output), "recall@10", round(float(recall), 4),
                  "p50/p95 ms", np.percentile(elapsed, [50,95]).round(2))
            results.append(output)
        assert results[0] == results[1]
        print("Top-k unchanged after stopping peer 0")


if __name__ == "__main__":
    run()
