import metadata from "./skin-metadata.json";

export type Skin = keyof typeof metadata;
type SkinScheme = "dark" | "light";

const orderedSkins = (Object.keys(metadata) as Skin[])
  .sort((a, b) => metadata[a].order - metadata[b].order);

export function isLightSkin(skin: Skin): boolean {
  return metadata[skin]?.scheme === "light";
}

export function skinsForScheme(scheme: SkinScheme): Skin[] {
  return orderedSkins.filter((skin) => metadata[skin].scheme === scheme);
}
