// The full address is always used for commands. A suffix is presentation
// metadata only when it matches the row's entire durable session ID.
export type Address = { name: string; sessionId?: string };

export function addressSuffix(row: Address): string {
  const id = row.sessionId;
  if (!id || !/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(id)
    || !/[1-9a-f]/.test(id)) return "";
  const suffix = "--sid-" + id;
  return row.name.endsWith(suffix) && row.name.lastIndexOf("/") + 1 < row.name.length - suffix.length ? suffix : "";
}

export function visibleName(row: Address): string {
  return row.name.slice(0, row.name.length - addressSuffix(row).length);
}

export function shortSessionId(row: Address): string {
  return addressSuffix(row) ? row.sessionId!.slice(0, 8) : "";
}
