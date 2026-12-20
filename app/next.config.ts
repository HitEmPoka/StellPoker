import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  output: "standalone",
  async headers() {
    const cspHeader =
      "default-src 'self'; " +
      "script-src 'self' 'unsafe-inline' 'unsafe-eval' https://cdn.jsdelivr.net; " +
      "connect-src 'self' ws: wss:; " +
      "style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; " +
      "font-src 'self' https://fonts.gstatic.com; " +
      "img-src 'self' data: https:; " +
      "frame-src 'none'; " +
      "form-action 'self'; " +
      "base-uri 'self'; " +
      "object-src 'none'; " +
      "upgrade-insecure-requests";

    const cspReportUri =
      process.env.CSP_REPORT_URI?.trim() || "/api/csp-report";

    // Issue #938: static art and audio in /public are served with a one-year
    // immutable cache so preloaded sprites are reused without revalidation.
    // These files are not content-hashed: replace an asset under a new file
    // name (or bump a `?v=` query) rather than overwriting it in place.
    const immutableAssetHeaders = [
      { key: "Cache-Control", value: "public, max-age=31536000, immutable" },
    ];

    return [
      { source: "/cat_sprites/:path*", headers: immutableAssetHeaders },
      { source: "/icons/:path*", headers: immutableAssetHeaders },
      { source: "/music/:path*", headers: immutableAssetHeaders },
      {
        source: "/:path*",
        headers: [
          {
            key: "X-Frame-Options",
            value: "DENY",
          },
          {
            key: "X-Content-Type-Options",
            value: "nosniff",
          },
          {
            key: "X-XSS-Protection",
            value: "1; mode=block",
          },
          {
            key: "Referrer-Policy",
            value: "strict-origin-when-cross-origin",
          },
          {
            key: "Permissions-Policy",
            value: "camera=(), microphone=(), geolocation=()",
          },
          {
            key: "Content-Security-Policy-Report-Only",
            value: `${cspHeader}; report-uri ${cspReportUri}; report-to csp-endpoint`,
          },
          {
            key: "Reporting-Endpoints",
            value: `csp-endpoint="${cspReportUri}"`,
          },
        ],
      },
    ];
  },
};

export default nextConfig;
