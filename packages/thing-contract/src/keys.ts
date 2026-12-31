import { assertSegment, assertSeq, assertVersion } from "./gen/domain";

export function surfaceKey(providerId: string, label: string): string {
  return `thing:surface:${providerId}.${assertSegment(label)}`;
}

export function providerOfSurfaceKey(key: string): string | null {
  const prefix = "thing:surface:";
  if (!key.startsWith(prefix)) return null;
  const rest = key.slice(prefix.length);
  const lastDot = rest.lastIndexOf(".");
  if (lastDot <= 0 || lastDot >= rest.length - 1) return null;
  const provider = rest.slice(0, lastDot);
  const label = rest.slice(lastDot + 1);
  if (provider.trim().length === 0 || label.trim().length === 0) return null;
  return provider;
}

export function compositionKey(publisher: string, name: string, versionNumber: number | bigint): string {
  return `thing:composition:${publisher}.${assertSegment(name)}.v${assertVersion(versionNumber)}`;
}

export function invocationKey(invocationId: string): string {
  return `thing:invocation:${invocationId}`;
}

export function resultKey(invocationId: string, position: number): string {
  return `thing:result:${invocationId}.${assertSeq(position)}`;
}

export function assetCatalogKey(providerId: string, catalogId: string): string {
  return `thing:asset_catalog:${providerId}.${assertSegment(catalogId)}`;
}
