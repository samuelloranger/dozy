import { defineConfig } from "vitepress";

const rawHostname = process.env.DOCS_HOSTNAME;
// VitePress sitemap expects a full URL; secrets may hold a bare hostname.
const base = process.env.DOCS_BASE || "/";
const hostname = rawHostname
  ? (() => {
      const url = new URL(
        /^https?:\/\//.test(rawHostname) ? rawHostname : `https://${rawHostname}`,
      );
      // Sitemap entries are hostname + page path; include the base so
      // sub-site pages don't point at the portal root.
      if (url.pathname === "/" && base !== "/") url.pathname = base;
      return url.toString(); // keep trailing slash: sitemap resolves pages relative to it
    })()
  : undefined;

export default defineConfig({
  lang: "en-US",
  base,
  title: "dozy",
  description: "Safely watch, review, and apply Docker Compose image updates",
  ...(hostname ? { sitemap: { hostname } } : {}),
  cleanUrls: true,
  // Maintainer notes and history that live under docs/ but are not site pages.
  srcExclude: ["releasing.md", "specs/**", "screenshots/**"],
  appearance: false,
  themeConfig: {
    logo: { src: "/icon.svg", alt: "dozy" },
    nav: [
      { text: "Guide", link: "/getting-started" },
      { text: "Configuration", link: "/configuration" },
      { text: "CLI", link: "/cli" },
    ],
    sidebar: [
      {
        text: "Guide",
        items: [
          { text: "Getting started", link: "/getting-started" },
          { text: "How it works", link: "/how-it-works" },
          { text: "Configuration", link: "/configuration" },
          { text: "Notifications", link: "/notifications" },
          { text: "Security model", link: "/security" },
          { text: "Self-update", link: "/self-update" },
          { text: "CLI reference", link: "/cli" },
          { text: "FAQ", link: "/faq" },
        ],
      },
    ],
    socialLinks: [{ icon: "github", link: "https://github.com/samuelloranger/dozy" }],
    outline: [2, 3],
  },
});
