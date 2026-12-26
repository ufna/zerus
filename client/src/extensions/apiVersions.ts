// Compiled extension APIs have their own version lines. Package contracts
// remain in the native validator. No desktop or package release number
// participates in either comparison.
export type ApiVersion = Readonly<{ major: number; minor: number }>;

export function validApiVersion(version?: ApiVersion): version is ApiVersion {
  return !!version && Number.isInteger(version.major) && version.major >= 1 && version.major <= 65535
    && Number.isInteger(version.minor) && version.minor >= 0 && version.minor <= 65535;
}

export function supportsVersion(available: ApiVersion | undefined, required: ApiVersion): boolean {
  return validApiVersion(available) && validApiVersion(required) && available.major === required.major && available.minor >= required.minor;
}
