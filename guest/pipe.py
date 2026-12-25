# Joins whoever enters with a program of the machine that listens in a file.
import socket, sys, threading

program = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
program.connect(sys.argv[1])


def send():
    while content := sys.stdin.buffer.raw.read(65536):
        program.sendall(content)
    program.shutdown(socket.SHUT_WR)


threading.Thread(target=send, daemon=True).start()
while content := program.recv(65536):
    sys.stdout.buffer.write(content)
    sys.stdout.buffer.flush()
