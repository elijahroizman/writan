<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">
  <!-- Drawn by Writan, version 1. Writan replaces this file when it ships a newer drawing. Delete this comment to keep your own changes. -->
  <title>Writan</title>
  <desc>Writan's mark on its own: a W made of three sheets of paper in the main color, the left sheet lit and the right one in shade, with a hard shadow.</desc>
  <defs>
    <linearGradient id="main" gradientUnits="userSpaceOnUse" x1="45" y1="56" x2="155" y2="148">
      <stop stop-color="{{ icon_main }}"/>
      <stop offset="1" stop-color="{{ icon_main_end }}"/>
    </linearGradient>
    <!-- The logo's sheets on its 200 unit square (Logo in Writan's src/components/ui.tsx). The
         outer two stop short of the middle one, leaving the gap the app icon's tile shows through. -->
    <path id="left" d="M45 56H67L79.04 98.59L67.71 136.35Z"/>
    <path id="right" d="M155 56H133L120.96 98.59L132.29 136.35Z"/>
    <path id="middle" d="M71 148L89 88H111L129 148H107L100 124.7L93 148Z"/>
    <clipPath id="far">
      <rect x="100" y="80" width="40" height="80"/>
    </clipPath>
  </defs>
  <g transform="translate(256 256) scale(1.2) translate(-256 -256)">
    <g transform="translate(256 252) scale(3.15) translate(-100 -102)" stroke-linejoin="round">
      <!-- One hard shadow, as Hype's slides. -->
      <g fill="{{ icon_shadow }}" stroke="{{ icon_shadow }}" transform="translate(0 2.8)">
        <use href="#left" stroke-width="4"/>
        <use href="#right" stroke-width="4"/>
        <use href="#middle" stroke-width="3"/>
      </g>
      <g fill="url(#main)" stroke="url(#main)">
        <use href="#left" stroke-width="4"/>
        <use href="#right" stroke-width="4"/>
        <use href="#middle" stroke-width="3"/>
      </g>
      <!-- The left sheet lit, the right one in shade, and the middle sheet's right half a little darker. -->
      <use href="#left" fill="{{ icon_paper }}" stroke="{{ icon_paper }}" stroke-width="4" opacity=".45"/>
      <use href="#right" fill="{{ icon_shadow }}" stroke="{{ icon_shadow }}" stroke-width="4" opacity=".35"/>
      <use href="#middle" clip-path="url(#far)" fill="{{ icon_shadow }}" stroke="{{ icon_shadow }}" stroke-width="3" opacity=".18"/>
    </g>
  </g>
</svg>
