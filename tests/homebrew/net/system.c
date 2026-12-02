// SPDX-License-Identifier: GPL-3.0-or-later
// System functions UWP titles call around networking and files:
// GetAdaptersAddresses/GetBestInterfaceEx (iphlpapi), SIDs and ACLs
// (advapi32), and the free-threaded marshaler (COM).
#define COBJMACROS
#include <winsock2.h>
#include <ws2tcpip.h>
#include <iphlpapi.h>
#include <aclapi.h>
#include <sddl.h>
#include <objbase.h>
#include <stdio.h>
#include <string.h>

static int failures;
#define CHECK(c) do { if (c) printf("ok   %s\n", #c); else { printf("FAIL %s (line %d)\n", #c, __LINE__); failures++; } } while (0)

static void adapters(void) {
    ULONG size = 0;
    CHECK(GetAdaptersAddresses(AF_UNSPEC, GAA_FLAG_SKIP_MULTICAST, NULL, NULL, &size) == ERROR_BUFFER_OVERFLOW && size > 0);
    IP_ADAPTER_ADDRESSES *list = malloc(size);
    CHECK(GetAdaptersAddresses(AF_UNSPEC, GAA_FLAG_SKIP_MULTICAST, NULL, list, &size) == NO_ERROR);
    int loopback = 0, adapters = 0;
    DWORD lo_index = 0;
    for (IP_ADAPTER_ADDRESSES *a = list; a; a = a->Next) {
        adapters++;
        printf("     adapter %s (%ls), type %lu, %s\n", a->AdapterName, a->FriendlyName, a->IfType,
               a->OperStatus == IfOperStatusUp ? "up" : "down");
        for (IP_ADAPTER_UNICAST_ADDRESS *u = a->FirstUnicastAddress; u; u = u->Next) {
            char host[64] = "?";
            getnameinfo(u->Address.lpSockaddr, u->Address.iSockaddrLength, host, sizeof host, NULL, 0, NI_NUMERICHOST);
            printf("       %s/%u\n", host, u->OnLinkPrefixLength);
            if (a->IfType == IF_TYPE_SOFTWARE_LOOPBACK && strcmp(host, "127.0.0.1") == 0 && u->OnLinkPrefixLength == 8) {
                loopback = 1;
                lo_index = a->IfIndex;
            }
        }
    }
    CHECK(adapters >= 1 && loopback);
    size = 0;
    GetAdaptersAddresses(AF_INET6, 0, NULL, NULL, &size);
    IP_ADAPTER_ADDRESSES *v6 = malloc(size ? size : 1);
    ULONG r = GetAdaptersAddresses(AF_INET6, 0, NULL, v6, &size);
    int only_v6 = 1;
    if (r == NO_ERROR)
        for (IP_ADAPTER_ADDRESSES *a = v6; a; a = a->Next)
            for (IP_ADAPTER_UNICAST_ADDRESS *u = a->FirstUnicastAddress; u; u = u->Next)
                only_v6 &= u->Address.lpSockaddr->sa_family == AF_INET6;
    CHECK((r == NO_ERROR || r == ERROR_NO_DATA) && only_v6);
    CHECK(GetAdaptersAddresses(12345, 0, NULL, NULL, &size) == ERROR_INVALID_PARAMETER);

    struct sockaddr_in to = {0};
    to.sin_family = AF_INET;
    to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    DWORD index = 0;
    CHECK(GetBestInterfaceEx((struct sockaddr *)&to, &index) == NO_ERROR && index == lo_index);
    free(list);
    free(v6);
}

static void security(void) {
    PSID sid = NULL;
    CHECK(ConvertStringSidToSidW(L"S-1-15-2-1", &sid) && IsValidSid(sid) && GetLengthSid(sid) == 16);
    PSID bad = NULL;
    CHECK(!ConvertStringSidToSidW(L"not a sid", &bad) && GetLastError() == ERROR_INVALID_SID);

    // What RetroArch does to the folders it creates.
    PACL old = NULL, acl = NULL;
    PSECURITY_DESCRIPTOR sd = NULL;
    HANDLE file = GetStdHandle(STD_OUTPUT_HANDLE);
    CHECK(GetSecurityInfo(file, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, &old, NULL, &sd) == ERROR_SUCCESS);
    CHECK(old && old->AclRevision == ACL_REVISION && old->AceCount == 1);
    EXPLICIT_ACCESSW ea = {0};
    ea.grfAccessPermissions = GENERIC_READ | GENERIC_WRITE;
    ea.grfAccessMode = GRANT_ACCESS;
    ea.grfInheritance = SUB_CONTAINERS_AND_OBJECTS_INHERIT;
    ea.Trustee.TrusteeForm = TRUSTEE_IS_SID;
    ea.Trustee.TrusteeType = TRUSTEE_IS_WELL_KNOWN_GROUP;
    ea.Trustee.ptstrName = (LPWSTR)sid;
    CHECK(SetEntriesInAclW(1, &ea, old, &acl) == ERROR_SUCCESS && acl && acl->AceCount == 2);
    ACCESS_ALLOWED_ACE *ace = NULL;
    CHECK(GetAce(acl, 1, (void **)&ace) && ace->Header.AceType == ACCESS_ALLOWED_ACE_TYPE &&
          ace->Mask == (GENERIC_READ | GENERIC_WRITE) && EqualSid((PSID)&ace->SidStart, sid));
    CHECK(SetSecurityInfo(file, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, acl, NULL) == ERROR_SUCCESS);
    LocalFree(acl);
    LocalFree(sd);
    LocalFree(sid);
}

static void marshaler(void) {
    IUnknown *ftm = NULL;
    CHECK(CoCreateFreeThreadedMarshaler(NULL, &ftm) == S_OK && ftm);
    IMarshal *m = NULL;
    CHECK(IUnknown_QueryInterface(ftm, &IID_IMarshal, (void **)&m) == S_OK && m);
    IUnknown *other = (IUnknown *)1;
    CHECK(IUnknown_QueryInterface(ftm, &IID_IClassFactory, (void **)&other) == E_NOINTERFACE && other == NULL);
    IMarshal_Release(m);
    CHECK(IUnknown_Release(ftm) == 0);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    adapters();
    security();
    marshaler();
    if (failures) {
        printf("%d check(s) failed\n", failures);
        return 1;
    }
    printf("all checks passed\n");
    return 0;
}
