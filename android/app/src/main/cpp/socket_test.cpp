#include "socket_core.h"
#include <cassert>
#include <cstdio>
#include <unistd.h>
#include <thread>
#include <array>

int main() {
    assert(rnmd::set_window(-1, 2048) < 0);
    const int server = socket(AF_INET, SOCK_STREAM, 0);
    assert(server >= 0);
    sockaddr_in addr{};
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    assert(bind(server, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0);
    assert(listen(server, 1) == 0);
    socklen_t len = sizeof(addr);
    assert(getsockname(server, reinterpret_cast<sockaddr*>(&addr), &len) == 0);
    std::thread peer([&] {
        int fd = accept(server, nullptr, nullptr);
        assert(fd >= 0);
        std::array<char, 32768> payload{};
        size_t sent = 0;
        while (sent < payload.size()) {
            auto n = send(fd, payload.data() + sent, payload.size() - sent, 0);
            assert(n > 0);
            sent += static_cast<size_t>(n);
        }
        close(fd);
    });
    const int fd = socket(AF_INET, SOCK_STREAM, 0);
    assert(fd >= 0);
    assert(rnmd::set_window(fd, 0) < 0);
    assert(rnmd::set_window(fd, 2048) > 0);
    assert(connect(fd, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0);
    tcp_info info{};
    assert(rnmd::tcp_snapshot(fd, info));
    std::array<char, 4096> buf{};
    size_t received = 0;
    while (true) {
        auto n = recv(fd, buf.data(), buf.size(), 0);
        assert(n >= 0);
        if (!n) break;
        if (received == 0) assert(rnmd::set_window(fd, 65535) > 0);
        received += static_cast<size_t>(n);
    }
    assert(received == 32768);
    close(fd);
    peer.join();
    close(server);
    std::puts("RNMD native socket loopback: PASS");
}
