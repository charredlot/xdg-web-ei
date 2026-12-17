#!/usr/bin/env python3
import sys
import dbus

TABLES = ["screencast", "remote-desktop", "input-capture"]

bus = dbus.SessionBus()
proxy = bus.get_object(
    "org.freedesktop.impl.portal.PermissionStore",
    "/org/freedesktop/impl/portal/PermissionStore",
)
store = dbus.Interface(proxy, "org.freedesktop.impl.portal.PermissionStore")


def get_tokens(table):
    try:
        return [str(t) for t in store.List(table)]
    except dbus.DBusException:
        return []


def list_tokens():
    found = False
    for table in TABLES:
        tokens = get_tokens(table)
        if tokens:
            found = True
            print(f"[{table}]")
            for token in tokens:
                perms, _ = store.Lookup(table, token)
                apps = ", ".join(str(k) or "host" for k in perms.keys())
                print(f"  {token}  (app: {apps})")
    if not found:
        print("No restore tokens found.")


def revoke(target=None):
    count = 0
    for table in TABLES:
        for token in get_tokens(table):
            if target is None or token == target:
                store.Delete(table, token)
                print(f"Revoked '{token}' from [{table}]")
                count += 1
    if count == 0:
        sys.exit(f"Token '{target}' not found." if target else "No restore tokens to revoke.")


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "list" and len(sys.argv) == 2:
        list_tokens()
    elif cmd == "revoke" and len(sys.argv) == 3:
        revoke(sys.argv[2])
    elif cmd == "revoke-all" and len(sys.argv) == 2:
        revoke()
    else:
        sys.exit(f"Usage: {sys.argv[0]} <list | revoke <token> | revoke-all>")
