import { defineConfig } from "vitepress";

const hostname = process.env.DOCS_HOSTNAME;

export default defineConfig({
  lang: "en-US",
  // Production serves the site under samlo.cloud/dozy/, so that is the default;
  // set DOCS_BASE=/ to preview at a domain root instead.
  base: process.env.DOCS_BASE || "/dozy/",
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
