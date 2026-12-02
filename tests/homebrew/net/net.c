// SPDX-License-Identifier: GPL-3.0-or-later
// Winsock: TCP and UDP over loopback, non-blocking I/O, WSAPoll and
// select, socket options, name resolution, errors.
#include <winsock2.h>
#include <ws2tcpip.h>
#include <stdio.h>
#include <string.h>

static int failures;
#define CHECK(c) do { if (c) printf("ok   %s\n", #c); else { printf("FAIL %s (line %d, WSA error %d)\n", #c, __LINE__, WSAGetLastError()); failures++; } } while (0)

static unsigned short port_of(SOCKET s) {
    struct sockaddr_in a;
    int len = sizeof a;
    getsockname(s, (struct sockaddr *)&a, &len);
    return ntohs(a.sin_port);
}

int main(void) {
    WSADATA wsa;
    CHECK(WSAStartup(MAKEWORD(2, 2), &wsa) == 0);
    CHECK(wsa.wVersion == MAKEWORD(2, 2) && strcmp(wsa.szDescription, "WinSock 2.0") == 0);

    /* TCP: listen on an ephemeral loopback port, connect, accept. */
    SOCKET srv = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    CHECK(srv != INVALID_SOCKET);
    BOOL yes = TRUE;
    CHECK(setsockopt(srv, SOL_SOCKET, SO_REUSEADDR, (const char *)&yes, sizeof yes) == 0);
    struct sockaddr_in addr = {0};
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = inet_addr("127.0.0.1");
    CHECK(bind(srv, (struct sockaddr *)&addr, sizeof addr) == 0);
    CHECK(listen(srv, SOMAXCONN) == 0);
    unsigned short port = port_of(srv);
    CHECK(port != 0);

    SOCKET cli = socket(AF_INET, SOCK_STREAM, 0);
    addr.sin_port = htons(port);
    CHECK(connect(cli, (struct sockaddr *)&addr, sizeof addr) == 0);
    struct sockaddr_in peer;
    int plen = sizeof peer;
    SOCKET conn = accept(srv, (struct sockaddr *)&peer, &plen);
    CHECK(conn != INVALID_SOCKET);
    CHECK(peer.sin_family == AF_INET && plen == sizeof peer);
    CHECK(strcmp(inet_ntoa(peer.sin_addr), "127.0.0.1") == 0);

    int type = 0, tlen = sizeof type;
    CHECK(getsockopt(cli, SOL_SOCKET, SO_TYPE, (char *)&type, &tlen) == 0 && type == SOCK_STREAM);
    CHECK(setsockopt(cli, IPPROTO_TCP, TCP_NODELAY, (const char *)&yes, sizeof yes) == 0);
    DWORD ms = 1500, got = 0;
    int glen = sizeof got;
    CHECK(setsockopt(conn, SOL_SOCKET, SO_RCVTIMEO, (const char *)&ms, sizeof ms) == 0);
    CHECK(getsockopt(conn, SOL_SOCKET, SO_RCVTIMEO, (char *)&got, &glen) == 0 && got == 1500);

    CHECK(send(cli, "hello", 5, 0) == 5);
    char buf[64] = {0};
    CHECK(recv(conn, buf, sizeof buf, 0) == 5 && memcmp(buf, "hello", 5) == 0);

    /* Non-blocking: an empty socket reports WSAEWOULDBLOCK. */
    u_long on = 1;
    CHECK(ioctlsocket(conn, FIONBIO, &on) == 0);
    CHECK(recv(conn, buf, sizeof buf, 0) == SOCKET_ERROR && WSAGetLastError() == WSAEWOULDBLOCK);

    /* WSAPoll and select see data arrive. */
    send(cli, "xyz", 3, 0);
    WSAPOLLFD pfd = {conn, POLLRDNORM, 0};
    CHECK(WSAPoll(&pfd, 1, 1000) == 1 && (pfd.revents & POLLRDNORM));
    u_long avail = 0;
    CHECK(ioctlsocket(conn, FIONREAD, &avail) == 0 && avail == 3);
    fd_set rd;
    FD_ZERO(&rd);
    FD_SET(conn, &rd);
    struct timeval tv = {1, 0};
    CHECK(select(0, &rd, NULL, NULL, &tv) == 1 && FD_ISSET(conn, &rd));
    CHECK(recv(conn, buf, sizeof buf, 0) == 3);

    /* The peer closing shows up as end of stream. */
    closesocket(cli);
    on = 0;
    ioctlsocket(conn, FIONBIO, &on);
    CHECK(recv(conn, buf, sizeof buf, 0) == 0);
    closesocket(conn);

    /* Nothing listens here any more: connection refused. */
    closesocket(srv);
    SOCKET late = socket(AF_INET, SOCK_STREAM, 0);
    CHECK(connect(late, (struct sockaddr *)&addr, sizeof addr) == SOCKET_ERROR && WSAGetLastError() == WSAECONNREFUSED);
    closesocket(late);

    /* UDP. */
    SOCKET u1 = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP), u2 = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    addr.sin_port = 0;
    CHECK(bind(u1, (struct sockaddr *)&addr, sizeof addr) == 0);
    addr.sin_port = htons(port_of(u1));
    CHECK(sendto(u2, "datagram", 8, 0, (struct sockaddr *)&addr, sizeof addr) == 8);
    struct sockaddr_in from;
    int flen = sizeof from;
    CHECK(recvfrom(u1, buf, sizeof buf, 0, (struct sockaddr *)&from, &flen) == 8 && memcmp(buf, "datagram", 8) == 0);
    CHECK(from.sin_family == AF_INET && ntohs(from.sin_port) == port_of(u2));
    closesocket(u1);
    closesocket(u2);

    /* Name resolution (numeric, so no network is needed). */
    struct addrinfo hints = {0}, *res = NULL;
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_NUMERICHOST;
    CHECK(getaddrinfo("127.0.0.1", "8080", &hints, &res) == 0 && res);
    if (res) {
        struct sockaddr_in *sa = (struct sockaddr_in *)res->ai_addr;
        CHECK(res->ai_family == AF_INET && res->ai_addrlen == sizeof *sa);
        CHECK(sa->sin_family == AF_INET && ntohs(sa->sin_port) == 8080);
        char host[64], serv[16];
        CHECK(getnameinfo(res->ai_addr, (int)res->ai_addrlen, host, sizeof host, serv, sizeof serv,
                          NI_NUMERICHOST | NI_NUMERICSERV) == 0);
        CHECK(strcmp(host, "127.0.0.1") == 0 && strcmp(serv, "8080") == 0);
        freeaddrinfo(res);
    }
    CHECK(getaddrinfo("not an address", NULL, &hints, &res) == WSAHOST_NOT_FOUND);

    /* IPv6 loopback, when the host has it. */
    SOCKET s6 = socket(AF_INET6, SOCK_STREAM, 0);
    if (s6 != INVALID_SOCKET) {
        struct sockaddr_in6 a6 = {0};
        a6.sin6_family = AF_INET6;
        a6.sin6_addr = in6addr_loopback;
        if (bind(s6, (struct sockaddr *)&a6, sizeof a6) == 0) {
            int len6 = sizeof a6;
            CHECK(getsockname(s6, (struct sockaddr *)&a6, &len6) == 0 && a6.sin6_family == AF_INET6);
        } else {
            printf("skip IPv6 loopback (not available)\n");
        }
        closesocket(s6);
    }

    CHECK(WSACleanup() == 0);
    if (failures) {
        printf("%d checks failed\n", failures);
        return 1;
    }
    printf("all checks passed\n");
    return 0;
}
