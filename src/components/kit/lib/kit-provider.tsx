"use client";

/**
 * Lets an app swap the link and image elements kit components render (the kit).
 *
 * Without a provider, kit renders a plain `<a>` and `<img>`, so components work in any React app (Vite, Remix, Astro,
 * plain React). Wrap the app once to use your framework's or your own components instead:
 *
 *   import Link from "next/link";
 *   import Image from "next/image";
 *   import { KitProvider } from "@/components/kit/lib/kit-provider";
 *
 *   <KitProvider link={Link} image={Image}>{children}</KitProvider>
 *
 * Any component that accepts these props works, such as a locale-aware Link from next-intl or a React Router Link
 * wrapped to map `href` to `to`.
 */
import { createContext, createElement, useContext, useMemo, type AnchorHTMLAttributes, type ComponentType, type ImgHTMLAttributes, type ReactNode, type Ref } from "react";

/** The props kit passes to a link: an href plus ordinary anchor attributes. */
export interface KitLinkProps extends AnchorHTMLAttributes<HTMLAnchorElement> {
  href: string;
  ref?: Ref<HTMLAnchorElement>;
}

/**
 * The props kit passes to an image. A subset of next/image's props, so next/image can be passed as is: either `fill`
 * (cover the positioned parent) or `width` and `height`, plus `sizes` and `priority` as hints.
 */
export interface KitImageProps extends Omit<ImgHTMLAttributes<HTMLImageElement>, "src" | "alt" | "width" | "height" | "loading" | "srcSet"> {
  src: string;
  alt: string;
  width?: number;
  height?: number;
  /** Fills the nearest positioned parent, like next/image's `fill`. */
  fill?: boolean;
  /** Loads the image eagerly with high priority, like next/image's `priority`. */
  priority?: boolean;
  loading?: "eager" | "lazy";
  ref?: Ref<HTMLImageElement>;
}

export type KitLinkComponent = ComponentType<KitLinkProps>;
export type KitImageComponent = ComponentType<KitImageProps>;

/** The default link: a plain anchor. */
export function KitAnchor(props: KitLinkProps) {
  return <a {...props} />;
}

const fillStyle = { position: "absolute", inset: 0, width: "100%", height: "100%" } as const;

/** The default image: a plain, lazily decoded `<img>` that understands `fill` and `priority`. */
export function KitImg({ alt, fill, priority, loading, style, ...props }: KitImageProps) {
  // eslint-disable-next-line @next/next/no-img-element -- the framework-free default; pass next/image through KitProvider instead.
  return <img alt={alt} decoding="async" {...props} loading={loading ?? (priority ? "eager" : "lazy")} fetchPriority={priority ? "high" : props.fetchPriority} style={fill ? { ...fillStyle, ...style } : style} />;
}

interface KitComponents {
  link: KitLinkComponent;
  image: KitImageComponent;
}

const KitContext = createContext<KitComponents>({ link: KitAnchor, image: KitImg });

export interface KitProviderProps {
  /** The link component kit renders for navigation, such as next/link or your own wrapped Link. Defaults to `<a>`. */
  link?: KitLinkComponent;
  /** The image component kit renders for photos, such as next/image. Defaults to `<img>`. */
  image?: KitImageComponent;
  children: ReactNode;
}

/** Sets the link and image components for every kit component inside it. Nested providers inherit what they do not set. */
export function KitProvider({ link, image, children }: KitProviderProps) {
  const parent = useContext(KitContext);
  const value = useMemo(() => ({ link: link ?? parent.link, image: image ?? parent.image }), [link, image, parent]);
  return <KitContext.Provider value={value}>{children}</KitContext.Provider>;
}

/** The link component from the nearest KitProvider, or a plain anchor. */
export const useArcLink = () => useContext(KitContext).link;
/** The image component from the nearest KitProvider, or a plain img. */
export const useArcImage = () => useContext(KitContext).image;

/** What kit components render for a link: the provider's link component, or a plain anchor. */
export function KitLink(props: KitLinkProps) {
  return createElement(useArcLink(), props);
}

/** What kit components render for an image: the provider's image component, or a plain img. */
export function KitImage(props: KitImageProps) {
  return createElement(useArcImage(), props);
}
