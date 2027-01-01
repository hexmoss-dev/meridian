//! The symbolic drawings on the 16 grid, as SVG: strokes 1.5 wide with round
//! ends and joins in the ink, dots and small parts filled, parts a level does
//! not reach at 30%. Off and disabled states keep the silhouette unbroken at
//! full ink with a corner cross badge.

/// Each icon's context, name and drawing.
pub const ICONS: &[(&str, &str, &str)] = &[
    (
        "places",
        "folder",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 4.25A1.5 1.5 0 0 1 3 2.75H6.5L8 4.25H13A1.5 2 0 0 1 14.5 6.25V12.75A1.5 1.5 0 0 1 13 14.25H3A1.5 1.5 0 0 1 1.5 12.75Z" /></g>"##,
    ),
    (
        "places",
        "folder-open",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.75 13V4.25A1 1.5 0 0 1 2.75 2.75H6L8 5H11.75A1.5 1 0 0 1 13.25 6V7.5" /><path d="M1.75 13.25L3.593 7.5H14.75L13.01 13.25Z" /></g>"##,
    ),
    (
        "places",
        "user-home",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 7.25L8 1.75L14.5 7.25" /><path d="M3 5.75V13.25A1.75 1.25 0 0 0 4.75 14.5H11.25A1.75 1.25 0 0 0 13 13.25V5.75" /><path d="M6 14.5V10.5H10V14.5" /></g>"##,
    ),
    (
        "places",
        "user-desktop",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.762 2.25L13.238 2.25C14.426 2.25 14.75 2.654 14.75 3.842L14.75 9.998C14.75 11.186 14.426 11.75 13.238 11.75L2.762 11.75C1.574 11.75 1.25 11.186 1.25 9.998L1.25 3.842C1.25 2.654 1.574 2.25 2.762 2.25Z" /><path d="M8 11.75V13.75M5.5 13.75H10.5" /></g>"##,
    ),
    (
        "places",
        "folder-documents",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 14.75V1.25H9L13 5.25V14.75ZM9 1.25V5.25H13" /></g>"##,
    ),
    (
        "places",
        "folder-templates",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.25 14.25V5.75H7.25L10.25 8.75V14.25Z" /><path d="M5.75 3.25V1.75H7M9.5 1.75H10.5M13 1.75H14.25V3M14.25 5.5V7.25M14.25 9.75V11.25H13" /></g>"##,
    ),
    (
        "places",
        "folder-download",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25V10.75M3.75 7L8 10.75L12.25 7M2.25 14.75H13.75" /></g>"##,
    ),
    (
        "places",
        "folder-music",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 12.75V3.25L13.75 1.75V11.25" /><circle cx="3.75" cy="12.75" r="1.75" /><circle cx="12" cy="11.25" r="1.75" /></g>"##,
    ),
    (
        "places",
        "folder-pictures",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.188 2.75L12.812 2.75C14.188 2.75 14.75 3.062 14.75 4.438L14.75 11.562C14.75 12.938 14.188 13.25 12.812 13.25L3.188 13.25C1.812 13.25 1.25 12.938 1.25 11.562L1.25 4.438C1.25 3.062 1.812 2.75 3.188 2.75Z" /><path d="M1.25 11.25L5.25 7.75L8.75 11.25L10.75 9.75L14.1 12.9" /></g><circle cx="10.75" cy="6" r="0.85" fill="#2e3436" />"##,
    ),
    (
        "places",
        "folder-videos",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.062 2.75L11.938 2.75C13.987 2.75 14.75 3.263 14.75 5.312L14.75 10.688C14.75 12.737 13.987 13.25 11.938 13.25L4.062 13.25C2.013 13.25 1.25 12.737 1.25 10.688L1.25 5.312C1.25 3.263 2.013 2.75 4.062 2.75Z" /></g><path d="M6.25 5.625V10.375L10.5 8Z" fill="#2e3436" />"##,
    ),
    (
        "places",
        "folder-publicshare",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="5.5" cy="4.75" r="2.1" /><path d="M1.25 13.75V12.75A4.25 3.75 0 0 1 9.75 12.75V13.75Z" /><circle cx="11.75" cy="5.25" r="1.65" /><path d="M11.25 9.25A3.5 3.5 0 0 1 14.75 12.75V13.5H12.5" /></g>"##,
    ),
    (
        "places",
        "folder-remote",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><ellipse cx="8" cy="8" rx="2.75" ry="6.75" /><path d="M1.5 8H14.5" /></g>"##,
    ),
    (
        "places",
        "user-trash",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.75 3.25H14.25M5.75 3.25V1.75H10.25V3.25M5.75 3.25L10.25 3.25C12.247 3.25 13 4.055 13 6L13 11.75C13 14.062 12.247 14.5 10.25 14.5L5.75 14.5C3.753 14.5 3 14.062 3 11.75L3 6C3 4.055 3.753 3.25 5.75 3.25Z" /></g>"##,
    ),
    (
        "places",
        "user-trash-full",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.75 3.25H14.25M5.75 3.25V1.75H10.25V3.25M5.75 3.25L10.25 3.25C12.247 3.25 13 4.055 13 6L13 11.75C13 14.062 12.247 14.5 10.25 14.5L5.75 14.5C3.753 14.5 3 14.062 3 11.75L3 6C3 4.055 3.753 3.25 5.75 3.25Z" /><path d="M6.25 6.25V11.25M9.75 6.25V11.25" /></g>"##,
    ),
    (
        "places",
        "network-server",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 1.25L10.5 1.25C12.18 1.25 12.75 1.66 12.75 3L12.75 13C12.75 14.34 12.18 14.75 10.5 14.75L5.5 14.75C3.82 14.75 3.25 14.34 3.25 13L3.25 3C3.25 1.66 3.82 1.25 5.5 1.25Z" /><path d="M6.25 4.25H9.75M6.25 7.75H9.75" /></g><circle cx="8" cy="11.75" r="0.85" fill="#2e3436" />"##,
    ),
    (
        "places",
        "folder-activities",
        r##"<circle cx="13.25" cy="8.0" r="1.6" fill="#2e3436"/><circle cx="10.62" cy="12.55" r="1.6" fill="#2e3436"/><circle cx="5.38" cy="12.55" r="1.6" fill="#2e3436"/><circle cx="2.75" cy="8.0" r="1.6" fill="#2e3436"/><circle cx="5.37" cy="3.45" r="1.6" fill="#2e3436"/><circle cx="10.62" cy="3.45" r="1.6" fill="#2e3436"/>"##,
    ),
    (
        "places",
        "folder-backup",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.50 9.75L12.50 9.75C13.87 9.75 14.25 10.13 14.25 11.50L14.25 12.50C14.25 13.87 13.87 14.25 12.50 14.25L3.50 14.25C2.13 14.25 1.75 13.87 1.75 12.50L1.75 11.50C1.75 10.13 2.13 9.75 3.50 9.75z"/><path d="M4.5 7.25a4 4 0 0 1 7-2.5"/><path d="M11.75 1.75v3.25H8.5"/></g><circle cx="11" cy="12" r="0.75" fill="#2e3436"/>"##,
    ),
    (
        "places",
        "folder-books",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3.75C6.5 2.5 4.25 2 1.75 2.25v10c2.5-.25 4.75.25 6.25 1.5 1.5-1.25 3.75-1.75 6.25-1.5v-10C11.75 2 9.5 2.5 8 3.75zM8 3.75v10"/></g>"##,
    ),
    (
        "places",
        "folder-cloud",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.25 12.25H11.75A2.891 2.891 0 0 0 12.416 6.728A4.206 4.206 0 0 0 4.215 6.843A2.839 2.839 0 0 0 4.25 12.25Z" /></g>"##,
    ),
    (
        "places",
        "folder-favorites",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25L10.25 5.372L14.75 6.053L11.369 9.35L12.169 14L8 11.763L3.831 14L4.631 9.35L1.25 6.053L5.75 5.372Z" /></g>"##,
    ),
    (
        "places",
        "folder-git",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="4" cy="3.25" r="1.65" /><circle cx="4" cy="12.75" r="1.65" /><circle cx="12" cy="5.25" r="1.65" /><path d="M4 4.9V11.1M12 6.9C12 10.25 8.5 11.1 4 11.1" /></g>"##,
    ),
    (
        "places",
        "folder-image-people",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.43 1.5L11.57 1.5C14.014 1.5 14.5 1.986 14.5 4.43L14.5 11.57C14.5 14.014 14.014 14.5 11.57 14.5L4.43 14.5C1.986 14.5 1.5 14.014 1.5 11.57L1.5 4.43C1.5 1.986 1.986 1.5 4.43 1.5Z" /><circle cx="8" cy="6.25" r="1.75" /><path d="M3.75 14.5V14A4.184 3.068 0 0 1 12.25 14V14.5" /></g>"##,
    ),
    (
        "places",
        "folder-notes",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.35 1.75L11.65 1.75C13.29 1.75 13.75 2.21 13.75 3.85L13.75 12.15C13.75 13.79 13.29 14.25 11.65 14.25L4.35 14.25C2.71 14.25 2.25 13.79 2.25 12.15L2.25 3.85C2.25 2.21 2.71 1.75 4.35 1.75z"/><path d="M5.25 8.5h5.5M5.25 11.25h3.5"/></g><circle cx="5.25" cy="5" r="0.85" fill="#2e3436"/><circle cx="8" cy="5" r="0.85" fill="#2e3436"/><circle cx="10.75" cy="5" r="0.85" fill="#2e3436"/>"##,
    ),
    (
        "places",
        "folder-projects",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.649 4.25L12.351 4.25C14.181 4.25 14.5 4.887 14.5 6.717L14.5 11.793C14.5 13.623 14.181 14 12.351 14L3.649 14C1.819 14 1.5 13.623 1.5 11.793L1.5 6.717C1.5 4.887 1.819 4.25 3.649 4.25Z" /><path d="M5.25 4.25V2.75A1.5 1 0 0 1 6.75 1.75H9.25A1.5 1 0 0 1 10.75 2.75V4.25" /></g>"##,
    ),
    (
        "places",
        "folder-root",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 5H14M2 11H14M5.5 1.5L4.5 14.5M11.5 1.5L10.5 14.5" /></g>"##,
    ),
    (
        "places",
        "folder-temp",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 1.75H12.5M3.5 14.25H12.5M4.5 1.75C4.5 5.25 7 6.25 7 8C7 9.75 4.5 10.75 4.5 14.25M11.5 1.75C11.5 5.25 9 6.25 9 8C9 9.75 11.5 10.75 11.5 14.25"/></g><path d="M5.75 14Q8 10 10.25 14Z" fill="#2e3436"/>"##,
    ),
    (
        "places",
        "folder-torrent",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 1.75V8.25A6 6 0 0 0 14 8.25V1.75H10.75V8.25A2.75 2.75 0 0 1 5.25 8.25V1.75ZM2 5H5.25M10.75 5H14" /></g>"##,
    ),
    (
        "places",
        "folder-visiting",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.85 1.25L11.15 1.25C12.79 1.25 13.25 1.71 13.25 3.35L13.25 12.65C13.25 14.29 12.79 14.75 11.15 14.75L4.85 14.75C3.21 14.75 2.75 14.29 2.75 12.65L2.75 3.35C2.75 1.71 3.21 1.25 4.85 1.25z"/><path d="M6.75 4h2.5"/><circle cx="8" cy="7.75" r="1.75"/><path d="M4.75 12.5a3.25 2.5 0 0 1 6.5 0"/></g>"##,
    ),
    (
        "mimetypes",
        "application-x-generic",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 14.75V1.25H9L13 5.25V14.75ZM9 1.25V5.25H13" /></g>"##,
    ),
    (
        "mimetypes",
        "text-x-generic",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 14.75V1.25H9L13 5.25V14.75ZM9 1.25V5.25H13" /><path d="M6 8.25H10M6 11.25H8.5" /></g>"##,
    ),
    (
        "mimetypes",
        "x-office-document",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 14.75V1.25H9L13 5.25V14.75ZM9 1.25V5.25H13" /><path d="M6 8.25H10M6 11.25H10" /></g>"##,
    ),
    (
        "mimetypes",
        "image-x-generic",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.188 2.75L12.812 2.75C14.188 2.75 14.75 3.062 14.75 4.438L14.75 11.562C14.75 12.938 14.188 13.25 12.812 13.25L3.188 13.25C1.812 13.25 1.25 12.938 1.25 11.562L1.25 4.438C1.25 3.062 1.812 2.75 3.188 2.75Z" /><path d="M1.25 11.25L5.25 7.75L8.75 11.25L10.75 9.75L14.1 12.9" /></g><circle cx="10.75" cy="6" r="0.85" fill="#2e3436" />"##,
    ),
    (
        "mimetypes",
        "audio-x-generic",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 12.75V3.25L13.75 1.75V11.25" /><circle cx="3.75" cy="12.75" r="1.75" /><circle cx="12" cy="11.25" r="1.75" /></g>"##,
    ),
    (
        "mimetypes",
        "video-x-generic",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.062 2.75L11.938 2.75C13.987 2.75 14.75 3.263 14.75 5.312L14.75 10.688C14.75 12.737 13.987 13.25 11.938 13.25L4.062 13.25C2.013 13.25 1.25 12.737 1.25 10.688L1.25 5.312C1.25 3.263 2.013 2.75 4.062 2.75Z" /></g><path d="M6.25 5.625V10.375L10.5 8Z" fill="#2e3436" />"##,
    ),
    (
        "mimetypes",
        "package-x-generic",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.65 1.75L13.35 1.75C14.45 1.75 14.75 2.05 14.75 3.15L14.75 4.35C14.75 5.45 14.45 5.75 13.35 5.75L2.65 5.75C1.55 5.75 1.25 5.45 1.25 4.35L1.25 3.15C1.25 2.05 1.55 1.75 2.65 1.75z"/><path d="M2.75 5.75v7a1.5 1.5 0 0 0 1.5 1.5h7.5a1.5 1.5 0 0 0 1.5-1.5v-7M6.5 9h3"/></g>"##,
    ),
    (
        "mimetypes",
        "text-x-script",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.35 2.25L12.65 2.25C14.29 2.25 14.75 2.71 14.75 4.35L14.75 11.65C14.75 13.29 14.29 13.75 12.65 13.75L3.35 13.75C1.71 13.75 1.25 13.29 1.25 11.65L1.25 4.35C1.25 2.71 1.71 2.25 3.35 2.25z"/><path d="M6 5.75L4 8l2 2.25M10 5.75L12 8l-2 2.25"/></g>"##,
    ),
    (
        "mimetypes",
        "x-office-spreadsheet",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.25 2L12.75 2C14.227 2 14.5 2.381 14.5 4.25L14.5 11.75C14.5 13.619 14.227 14 12.75 14L3.25 14C1.773 14 1.5 13.619 1.5 11.75L1.5 4.25C1.5 2.381 1.773 2 3.25 2Z" /><path d="M1.5 6.75H14.5M8 6.75V14" /></g>"##,
    ),
    (
        "mimetypes",
        "x-office-presentation",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.762 2.25L13.238 2.25C14.426 2.25 14.75 2.654 14.75 3.842L14.75 9.998C14.75 11.186 14.426 11.75 13.238 11.75L2.762 11.75C1.574 11.75 1.25 11.186 1.25 9.998L1.25 3.842C1.25 2.654 1.574 2.25 2.762 2.25Z" /><path d="M8 11.75V13.75M5.5 13.75H10.5" /><path d="M5.5 8.75V7.25M8 8.75V5.25M10.5 8.75V6.5" /></g>"##,
    ),
    (
        "mimetypes",
        "font-x-generic",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 13.75L8 2.25L13 13.75M5 9.75H11" /></g>"##,
    ),
    (
        "mimetypes",
        "application-x-executable",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.062 2.25L11.938 2.25C13.987 2.25 14.75 2.638 14.75 4.688L14.75 11.312C14.75 13.362 13.987 13.75 11.938 13.75L4.062 13.75C2.013 13.75 1.25 13.362 1.25 11.312L1.25 4.688C1.25 2.638 2.013 2.25 4.062 2.25Z" /><path d="M5 6L7.5 8.25L5 10.5M8.75 10.75H11.25" /></g>"##,
    ),
    (
        "mimetypes",
        "application-certificate",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="6.25" r="4" /><path d="M6 9.5V14.5L8 13.25L10 14.5V9.5" /></g>"##,
    ),
    (
        "mimetypes",
        "application-x-firmware",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.828 4.25L10.172 4.25C11.463 4.25 11.75 4.537 11.75 5.828L11.75 10.172C11.75 11.463 11.463 11.75 10.172 11.75L5.828 11.75C4.537 11.75 4.25 11.463 4.25 10.172L4.25 5.828C4.25 4.537 4.537 4.25 5.828 4.25Z" /><path d="M6 1.25V4.25M10 1.25V4.25M6 11.75V14.75M10 11.75V14.75M1.25 6H4.25M1.25 10H4.25M11.75 6H14.75M11.75 10H14.75" /></g>"##,
    ),
    (
        "mimetypes",
        "application-x-sharedlib",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5.25L6.5 5.25C8.654 5.25 9.25 5.846 9.25 8C9.25 10.154 8.654 10.75 6.5 10.75L4 10.75C1.846 10.75 1.25 10.154 1.25 8C1.25 5.846 1.846 5.25 4 5.25Z" /><path d="M9.5 5.25L12 5.25C14.154 5.25 14.75 5.846 14.75 8C14.75 10.154 14.154 10.75 12 10.75L9.5 10.75C7.346 10.75 6.75 10.154 6.75 8C6.75 5.846 7.346 5.25 9.5 5.25Z" /></g>"##,
    ),
    (
        "mimetypes",
        "inode-symlink",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.25 13.75C2.25 8 5.25 5.25 13.5 5.25M10.25 2L13.75 5.25L10.25 8.5" /></g>"##,
    ),
    (
        "mimetypes",
        "model-x-generic",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25L14.25 4.75V11.25L8 14.75L1.75 11.25V4.75ZM1.75 4.75L8 8.25L14.25 4.75M8 8.25V14.75" /></g>"##,
    ),
    (
        "mimetypes",
        "x-office-address-book",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.35 2.25L12.65 2.25C14.29 2.25 14.75 2.71 14.75 4.35L14.75 11.65C14.75 13.29 14.29 13.75 12.65 13.75L3.35 13.75C1.71 13.75 1.25 13.29 1.25 11.65L1.25 4.35C1.25 2.71 1.71 2.25 3.35 2.25z"/></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><circle cx="5.5" cy="6.25" r="1.4"/><path d="M3.25 11.25a2.25 1.8 0 0 1 4.5 0M10 6.5h2.25M10 9.5h2.25"/></g>"##,
    ),
    (
        "mimetypes",
        "x-office-calendar",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.994 3L12.006 3C13.806 3 14.25 3.566 14.25 5.366L14.25 12.28C14.25 14.08 13.806 14.5 12.006 14.5L3.994 14.5C2.194 14.5 1.75 14.08 1.75 12.28L1.75 5.366C1.75 3.566 2.194 3 3.994 3Z" /><path d="M1.75 7H14.25M5.5 1.25V4M10.5 1.25V4" /></g>"##,
    ),
    (
        "mimetypes",
        "x-office-drawing",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.75 11.25C5.75 7.5 7.75 5.5 11.25 4.75"/><path d="M2.30 11.25L3.70 11.25C4.52 11.25 4.75 11.48 4.75 12.30L4.75 13.70C4.75 14.52 4.52 14.75 3.70 14.75L2.30 14.75C1.48 14.75 1.25 14.52 1.25 13.70L1.25 12.30C1.25 11.48 1.48 11.25 2.30 11.25z"/><path d="M12.30 1.25L13.70 1.25C14.52 1.25 14.75 1.48 14.75 2.30L14.75 3.70C14.75 4.52 14.52 4.75 13.70 4.75L12.30 4.75C11.48 4.75 11.25 4.52 11.25 3.70L11.25 2.30C11.25 1.48 11.48 1.25 12.30 1.25z"/></g>"##,
    ),
    (
        "devices",
        "computer",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.25 9.75V3.75A1 1 0 0 1 4.25 2.75H11.75A1 1 0 0 1 12.75 3.75V9.75" /><path d="M1.25 12.75H14.75" /></g>"##,
    ),
    (
        "devices",
        "video-display",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.762 2.25L13.238 2.25C14.426 2.25 14.75 2.654 14.75 3.842L14.75 9.998C14.75 11.186 14.426 11.75 13.238 11.75L2.762 11.75C1.574 11.75 1.25 11.186 1.25 9.998L1.25 3.842C1.25 2.654 1.574 2.25 2.762 2.25Z" /><path d="M8 11.75V13.75M5.5 13.75H10.5" /></g>"##,
    ),
    (
        "devices",
        "drive-harddisk",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.062 3.75L11.938 3.75C13.987 3.75 14.75 4.513 14.75 6.562L14.75 9.438C14.75 11.487 13.987 12.25 11.938 12.25L4.062 12.25C2.013 12.25 1.25 11.487 1.25 9.438L1.25 6.562C1.25 4.513 2.013 3.75 4.062 3.75Z" /></g><circle cx="11" cy="8" r="0.9" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "drive-harddisk-encrypted",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 11.25H4.062C2.013 11.25 1.25 10.487 1.25 8.438V5.562C1.25 3.513 2.013 2.75 4.062 2.75H11.938C13.987 2.75 14.75 3.513 14.75 5.562V5.75" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M11.4 11V9.65A1.35 1.35 0 0 1 14.1 9.65V11" /></g><path d="M11.15 11L14.35 11C15.055 11 15.25 11.195 15.25 11.9L15.25 14.35C15.25 15.055 15.055 15.25 14.35 15.25L11.15 15.25C10.445 15.25 10.25 15.055 10.25 14.35L10.25 11.9C10.25 11.195 10.445 11 11.15 11Z" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "drive-multidisk",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.842 1.25L12.158 1.25C13.346 1.25 13.75 1.574 13.75 2.762L13.75 5.138C13.75 6.326 13.346 6.75 12.158 6.75L3.842 6.75C2.654 6.75 2.25 6.326 2.25 5.138L2.25 2.762C2.25 1.574 2.654 1.25 3.842 1.25Z" /><path d="M3.842 9.25L12.158 9.25C13.346 9.25 13.75 9.674 13.75 10.862L13.75 13.238C13.75 14.426 13.346 14.75 12.158 14.75L3.842 14.75C2.654 14.75 2.25 14.426 2.25 13.238L2.25 10.862C2.25 9.674 2.654 9.25 3.842 9.25Z" /></g><circle cx="10.75" cy="4" r="0.75" fill="#2e3436" /><circle cx="10.75" cy="12" r="0.75" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "drive-removable-media",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.75 4.75V1.75H10.25V4.75" /><path d="M6.612 4.75L9.388 4.75C11.368 4.75 11.75 5.235 11.75 7.215L11.75 12.407C11.75 14.386 11.368 14.75 9.388 14.75L6.612 14.75C4.632 14.75 4.25 14.386 4.25 12.407L4.25 7.215C4.25 5.235 4.632 4.75 6.612 4.75Z" /></g>"##,
    ),
    (
        "devices",
        "drive-removable-media-encrypted",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.25 4.75V1.75H7.75V4.75" /><path d="M8 14.75H4.112C2.132 14.75 1.75 14.386 1.75 12.407V7.215C1.75 5.235 2.132 4.75 4.112 4.75H6.888C8.868 4.75 9.25 5.235 9.25 6.75" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M11.4 11V9.65A1.35 1.35 0 0 1 14.1 9.65V11" /></g><path d="M11.15 11L14.35 11C15.055 11 15.25 11.195 15.25 11.9L15.25 14.35C15.25 15.055 15.055 15.25 14.35 15.25L11.15 15.25C10.445 15.25 10.25 15.055 10.25 14.35L10.25 11.9C10.25 11.195 10.445 11 11.15 11Z" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "media-flash",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.75 1.5H9.75L13.25 5V13.5A1 1 0 0 1 12.25 14.5H3.75A1 1 0 0 1 2.75 13.5V2.5A1 1 0 0 1 3.75 1.5Z" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M5.25 5.25V7.25M7.625 5.25V7.25M10 5.25V7.25" /></g>"##,
    ),
    (
        "devices",
        "media-floppy",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.25 1.25H11.25L14.25 4.25V13.75A1.5 1 0 0 1 12.75 14.75H2.25A1 1 0 0 1 1.25 13.75V2.25A1 1 0 0 1 2.25 1.25Z" /><path d="M5 1.25V5H10.25V1.25M4.75 14.75V11H11.25V14.75" /></g>"##,
    ),
    (
        "devices",
        "media-optical",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /></g><circle cx="8" cy="8" r="1.1" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "drive-optical",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.062 5L11.938 5C13.987 5 14.75 5.388 14.75 7.438L14.75 8.438C14.75 10.487 13.987 11 11.938 11L4.062 11C2.013 11 1.25 10.487 1.25 8.438L1.25 7.438C1.25 5.388 2.013 5 4.062 5Z" /><path d="M4.75 8H8" /></g><circle cx="11.25" cy="8" r="0.75" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "phone",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6.5 1.25L9.5 1.25C11.1 1.25 11.75 1.66 11.75 3L11.75 13C11.75 14.34 11.1 14.75 9.5 14.75L6.5 14.75C4.9 14.75 4.25 14.34 4.25 13L4.25 3C4.25 1.66 4.9 1.25 6.5 1.25Z" /><path d="M7.25 12.25H8.75" /></g>"##,
    ),
    (
        "devices",
        "tablet",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5 1.25L11 1.25C12.72 1.25 13.25 1.66 13.25 3L13.25 13C13.25 14.34 12.72 14.75 11 14.75L5 14.75C3.28 14.75 2.75 14.34 2.75 13L2.75 3C2.75 1.66 3.28 1.25 5 1.25Z" /><path d="M7.25 12.25H8.75" /></g>"##,
    ),
    (
        "devices",
        "ebook-reader",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.922 1.25L11.078 1.25C12.266 1.25 12.75 1.574 12.75 2.762L12.75 13.238C12.75 14.426 12.266 14.75 11.078 14.75L4.922 14.75C3.734 14.75 3.25 14.426 3.25 13.238L3.25 2.762C3.25 1.574 3.734 1.25 4.922 1.25Z" /><path d="M6.25 5.25H9.75M6.25 7.75H9.75M6.25 10.25H8.25" /></g>"##,
    ),
    (
        "devices",
        "multimedia-player",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 1.25L10.5 1.25C12.18 1.25 12.75 1.66 12.75 3L12.75 13C12.75 14.34 12.18 14.75 10.5 14.75L5.5 14.75C3.82 14.75 3.25 14.34 3.25 13L3.25 3C3.25 1.66 3.82 1.25 5.5 1.25Z" /><circle cx="8" cy="10" r="1.75" /></g>"##,
    ),
    (
        "devices",
        "audio-headphones",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 10V7.5A6 6 0 0 1 14 7.5V10" /><path d="M2.75 9.25H3.25C4.275 9.25 4.75 9.5 4.75 10.5V12.75C4.75 13.75 4.275 14.25 3.25 14.25H2.75C1.725 14.25 1.25 13.75 1.25 12.75V10.5C1.25 9.5 1.725 9.25 2.75 9.25Z" /><path d="M12.75 9.25H13.25C14.275 9.25 14.75 9.5 14.75 10.5V12.75C14.75 13.75 14.275 14.25 13.25 14.25H12.75C11.725 14.25 11.25 13.75 11.25 12.75V10.5C11.25 9.5 11.725 9.25 12.75 9.25Z" /></g>"##,
    ),
    (
        "devices",
        "audio-headset",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 8.75V7.35A6 6 0 0 1 14 7.35V8.75" /><path d="M2.75 8.35L3.25 8.35C4.275 8.35 4.75 8.65 4.75 9.65L4.75 11.05C4.75 12.05 4.275 12.35 3.25 12.35L2.75 12.35C1.725 12.35 1.25 12.05 1.25 11.05L1.25 9.65C1.25 8.65 1.725 8.35 2.75 8.35Z" /><path d="M12.75 8.35L13.25 8.35C14.275 8.35 14.75 8.65 14.75 9.65L14.75 11.05C14.75 12.05 14.275 12.35 13.25 12.35L12.75 12.35C11.725 12.35 11.25 12.05 11.25 11.05L11.25 9.65C11.25 8.65 11.725 8.35 12.75 8.35Z" /><path d="M3 12.35C3 14.15 4.25 14.65 5.75 14.65H8.5" /></g>"##,
    ),
    (
        "devices",
        "audio-speakers",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 1.25L10.5 1.25C12.18 1.25 12.75 1.66 12.75 3L12.75 13C12.75 14.34 12.18 14.75 10.5 14.75L5.5 14.75C3.82 14.75 3.25 14.34 3.25 13L3.25 3C3.25 1.66 3.82 1.25 5.5 1.25Z" /><circle cx="8" cy="9.75" r="1.75" /></g><circle cx="8" cy="4.25" r="0.75" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "microphone",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25C9.371 1.25 9.75 1.629 9.75 3L9.75 7C9.75 8.371 9.371 8.75 8 8.75C6.629 8.75 6.25 8.371 6.25 7L6.25 3C6.25 1.629 6.629 1.25 8 1.25Z" /><path d="M3.25 7.5A4.59 4.59 0 0 0 12.75 7.5M8 12.25V14.75" /></g>"##,
    ),
    (
        "devices",
        "camera-photo",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 5.75A1.5 2 0 0 1 2.75 3.75H4.25L5.75 2.25H10.25L11.75 3.75H13.25A1.5 2 0 0 1 14.75 5.75V12.25A1.5 1.5 0 0 1 13.25 13.75H2.75A1.5 1.5 0 0 1 1.25 12.25Z" /><circle cx="8" cy="8.5" r="2.25" /></g>"##,
    ),
    (
        "devices",
        "camera-video",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.518 3.75L8.162 3.75C9.933 3.75 10.25 4.447 10.25 6.218L10.25 9.782C10.25 11.553 9.933 12.25 8.162 12.25L3.518 12.25C1.747 12.25 1.25 11.553 1.25 9.782L1.25 6.218C1.25 4.447 1.747 3.75 3.518 3.75Z" /><path d="M10.25 7L14.75 5V11L10.25 9" /></g>"##,
    ),
    (
        "devices",
        "camera-web",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="6.5" r="5.25" /><path d="M8 11.75V14.75M5 14.75H11" /></g><circle cx="8" cy="6.5" r="1.25" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "printer",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.25 5.25V2H11.75V5.25" /><path d="M4.25 11H3C1.66 11 1.25 10.75 1.25 9.25V7C1.25 5.5 1.66 5.25 3 5.25H13C14.34 5.25 14.75 5.5 14.75 7V9.25C14.75 10.75 14.34 11 13 11H11.75" /><path d="M4.25 9.25H11.75V14H4.25Z" /></g>"##,
    ),
    (
        "devices",
        "scanner",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6.5L13 6.5C14.34 6.5 14.75 6.77 14.75 8.25L14.75 11.25C14.75 12.97 14.34 13.5 13 13.5L3 13.5C1.66 13.5 1.25 12.97 1.25 11.25L1.25 8.25C1.25 6.77 1.66 6.5 3 6.5Z" /><path d="M2.25 2.75L13.75 6.5" /></g><circle cx="11.25" cy="10" r="0.75" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "input-keyboard",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3.25L13 3.25C14.34 3.25 14.75 3.82 14.75 5.5L14.75 10.5C14.75 12.18 14.34 12.75 13 12.75L3 12.75C1.66 12.75 1.25 12.18 1.25 10.5L1.25 5.5C1.25 3.82 1.66 3.25 3 3.25Z" /><path d="M5.25 9.75H10.75" /></g><circle cx="4" cy="6.75" r="0.75" fill="#2e3436" /><circle cx="6.67" cy="6.75" r="0.75" fill="#2e3436" /><circle cx="9.33" cy="6.75" r="0.75" fill="#2e3436" /><circle cx="12" cy="6.75" r="0.75" fill="#2e3436" />"##,
    ),
    (
        "devices",
        "input-mouse",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M7.8 1.25L8.2 1.25C11.372 1.25 12.25 2.128 12.25 5.3L12.25 10.7C12.25 13.872 11.372 14.75 8.2 14.75L7.8 14.75C4.628 14.75 3.75 13.872 3.75 10.7L3.75 5.3C3.75 2.128 4.628 1.25 7.8 1.25Z" /><path d="M8 3.75V6" /></g>"##,
    ),
    (
        "devices",
        "input-gaming",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 3.5C7 3.25 9 3.25 10.5 3.5C12.4 3.65 13.45 4.5 13.85 6.3C14.2 7.9 14.65 9.8 14.65 11.15C14.65 12.5 13.5 13.1 12.5 12.35C11.55 11.65 11.05 10.1 9.85 10.1H6.15C4.95 10.1 4.45 11.65 3.5 12.35C2.5 13.1 1.35 12.5 1.35 11.15C1.35 9.8 1.8 7.9 2.15 6.3C2.55 4.5 3.6 3.65 5.5 3.5Z"/></g><g fill="none" stroke="#2e3436" stroke-width="1.1" stroke-linecap="round" stroke-linejoin="round"><path d="M4.15 6.75H6.35M5.25 5.65V7.85"/></g><circle cx="11.5" cy="6" r="0.75" fill="#2e3436"/><circle cx="9.85" cy="7.5" r="0.75" fill="#2e3436"/>"##,
    ),
    (
        "devices",
        "input-tablet",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3.25L13 3.25C14.34 3.25 14.75 3.82 14.75 5.5L14.75 10.5C14.75 12.18 14.34 12.75 13 12.75L3 12.75C1.66 12.75 1.25 12.18 1.25 10.5L1.25 5.5C1.25 3.82 1.66 3.25 3 3.25Z" /><path d="M7.25 9.75L10.25 6.75" /></g>"##,
    ),
    (
        "devices",
        "modem",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 8.25L13 8.25C14.34 8.25 14.75 8.68 14.75 10L14.75 12C14.75 13.26 14.34 13.75 13 13.75L3 13.75C1.66 13.75 1.25 13.26 1.25 12L1.25 10C1.25 8.68 1.66 8.25 3 8.25Z" /><path d="M4 8.25L3 2.25M12 8.25L13 2.25" /></g><circle cx="4.25" cy="11" r="0.75" fill="#2e3436" /><circle cx="7.25" cy="11" r="0.75" fill="#2e3436" />"##,
    ),
    (
        "actions",
        "edit-copy",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M7.514 4.25L11.726 4.25C14.091 4.25 14.75 5.149 14.75 7.514L14.75 11.726C14.75 14.091 14.091 14.75 11.726 14.75L7.514 14.75C5.149 14.75 4.25 14.091 4.25 11.726L4.25 7.514C4.25 5.149 5.149 4.25 7.514 4.25Z" /><path d="M1.25 10.25V2.25A1 1 0 0 1 2.25 1.25H10.25" /></g>"##,
    ),
    (
        "actions",
        "edit-paste",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.75 2.75H4.25A1.5 1.5 0 0 0 2.75 4.25V12.75A1.5 1.5 0 0 0 4.25 14.25H11.75A1.5 1.5 0 0 0 13.25 12.75V4.25A1.5 1.5 0 0 0 11.75 2.75H10.25" /><path d="M6.674 1.25L9.326 1.25C10.232 1.25 10.25 1.348 10.25 2.254L10.25 3.248C10.25 4.155 10.232 4.25 9.326 4.25L6.674 4.25C5.768 4.25 5.75 4.155 5.75 3.248L5.75 2.254C5.75 1.348 5.768 1.25 6.674 1.25Z" /></g>"##,
    ),
    (
        "actions",
        "edit-undo",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.25 2L1.5 5.25L5.25 8.5M1.5 5.25H10.25A4.25 4.25 0 0 1 10.25 13.75H7.25" /></g>"##,
    ),
    (
        "actions",
        "edit-redo",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M10.75 2L14.5 5.25L10.75 8.5M14.5 5.25H5.75A4.25 4.25 0 0 0 5.75 13.75H8.75" /></g>"##,
    ),
    (
        "actions",
        "edit-clear",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 2.75H13A1.5 1.5 0 0 1 14.5 4.25V11.75A1.5 1.5 0 0 1 13 13.25H5.5L1.25 8Z" /><path d="M7.75 6.25L11.75 9.75M11.75 6.25L7.75 9.75" /></g>"##,
    ),
    (
        "actions",
        "document-save",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25V10.25M4 7L8 10.5L12 7M1.25 11V13.25A1.5 1.5 0 0 0 2.75 14.75H13.25A1.5 1.5 0 0 0 14.75 13.25V11" /></g>"##,
    ),
    (
        "actions",
        "go-top",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.25 1.25H13.75M8 14.75V5.5M3.75 8.75L8 5L12.25 8.75" /></g>"##,
    ),
    (
        "actions",
        "pan-start",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M10.25 3.5L5.75 8L10.25 12.5" /></g>"##,
    ),
    (
        "actions",
        "pan-end",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.75 3.5L10.25 8L5.75 12.5" /></g>"##,
    ),
    (
        "actions",
        "list-drag-handle",
        r##"<circle cx="5.5" cy="3" r="1" fill="#2e3436" /><circle cx="10.5" cy="3" r="1" fill="#2e3436" /><circle cx="5.5" cy="8" r="1" fill="#2e3436" /><circle cx="10.5" cy="8" r="1" fill="#2e3436" /><circle cx="5.5" cy="13" r="1" fill="#2e3436" /><circle cx="10.5" cy="13" r="1" fill="#2e3436" />"##,
    ),
    (
        "actions",
        "open-menu",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 2.5H14.75M1.25 8H14.75M1.25 13.5H14.75" /></g>"##,
    ),
    (
        "actions",
        "view-more",
        r##"<circle cx="8" cy="2.5" r="1.25" fill="#2e3436" /><circle cx="8" cy="8" r="1.25" fill="#2e3436" /><circle cx="8" cy="13.5" r="1.25" fill="#2e3436" />"##,
    ),
    (
        "actions",
        "view-more-horizontal",
        r##"<circle cx="2.5" cy="8" r="1.25" fill="#2e3436" /><circle cx="8" cy="8" r="1.25" fill="#2e3436" /><circle cx="13.5" cy="8" r="1.25" fill="#2e3436" />"##,
    ),
    (
        "actions",
        "view-app-grid",
        r##"<path d="M1.475 0.875L3.275 0.875C3.745 0.875 3.875 1.005 3.875 1.475L3.875 3.275C3.875 3.745 3.745 3.875 3.275 3.875L1.475 3.875C1.005 3.875 0.875 3.745 0.875 3.275L0.875 1.475C0.875 1.005 1.005 0.875 1.475 0.875Z" fill="#2e3436" /><path d="M7.1 0.875L8.9 0.875C9.37 0.875 9.5 1.005 9.5 1.475L9.5 3.275C9.5 3.745 9.37 3.875 8.9 3.875L7.1 3.875C6.63 3.875 6.5 3.745 6.5 3.275L6.5 1.475C6.5 1.005 6.63 0.875 7.1 0.875Z" fill="#2e3436" /><path d="M12.725 0.875L14.525 0.875C14.995 0.875 15.125 1.005 15.125 1.475L15.125 3.275C15.125 3.745 14.995 3.875 14.525 3.875L12.725 3.875C12.255 3.875 12.125 3.745 12.125 3.275L12.125 1.475C12.125 1.005 12.255 0.875 12.725 0.875Z" fill="#2e3436" /><path d="M1.475 6.5L3.275 6.5C3.745 6.5 3.875 6.63 3.875 7.1L3.875 8.9C3.875 9.37 3.745 9.5 3.275 9.5L1.475 9.5C1.005 9.5 0.875 9.37 0.875 8.9L0.875 7.1C0.875 6.63 1.005 6.5 1.475 6.5Z" fill="#2e3436" /><path d="M7.1 6.5L8.9 6.5C9.37 6.5 9.5 6.63 9.5 7.1L9.5 8.9C9.5 9.37 9.37 9.5 8.9 9.5L7.1 9.5C6.63 9.5 6.5 9.37 6.5 8.9L6.5 7.1C6.5 6.63 6.63 6.5 7.1 6.5Z" fill="#2e3436" /><path d="M12.725 6.5L14.525 6.5C14.995 6.5 15.125 6.63 15.125 7.1L15.125 8.9C15.125 9.37 14.995 9.5 14.525 9.5L12.725 9.5C12.255 9.5 12.125 9.37 12.125 8.9L12.125 7.1C12.125 6.63 12.255 6.5 12.725 6.5Z" fill="#2e3436" /><path d="M1.475 12.125L3.275 12.125C3.745 12.125 3.875 12.255 3.875 12.725L3.875 14.525C3.875 14.995 3.745 15.125 3.275 15.125L1.475 15.125C1.005 15.125 0.875 14.995 0.875 14.525L0.875 12.725C0.875 12.255 1.005 12.125 1.475 12.125Z" fill="#2e3436" /><path d="M7.1 12.125L8.9 12.125C9.37 12.125 9.5 12.255 9.5 12.725L9.5 14.525C9.5 14.995 9.37 15.125 8.9 15.125L7.1 15.125C6.63 15.125 6.5 14.995 6.5 14.525L6.5 12.725C6.5 12.255 6.63 12.125 7.1 12.125Z" fill="#2e3436" /><path d="M12.725 12.125L14.525 12.125C14.995 12.125 15.125 12.255 15.125 12.725L15.125 14.525C15.125 14.995 14.995 15.125 14.525 15.125L12.725 15.125C12.255 15.125 12.125 14.995 12.125 14.525L12.125 12.725C12.125 12.255 12.255 12.125 12.725 12.125Z" fill="#2e3436" />"##,
    ),
    (
        "actions",
        "view-grid",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.188 1.25L4.688 1.25C6.062 1.25 6.25 1.812 6.25 3.188L6.25 4.688C6.25 6.062 6.062 6.25 4.688 6.25L3.188 6.25C1.812 6.25 1.25 6.062 1.25 4.688L1.25 3.188C1.25 1.812 1.812 1.25 3.188 1.25Z" /><path d="M11.312 1.25L12.812 1.25C14.188 1.25 14.75 1.812 14.75 3.188L14.75 4.688C14.75 6.062 14.188 6.25 12.812 6.25L11.312 6.25C9.938 6.25 9.75 6.062 9.75 4.688L9.75 3.188C9.75 1.812 9.938 1.25 11.312 1.25Z" /><path d="M3.188 9.75L4.688 9.75C6.062 9.75 6.25 9.938 6.25 11.312L6.25 12.812C6.25 14.188 6.062 14.75 4.688 14.75L3.188 14.75C1.812 14.75 1.25 14.188 1.25 12.812L1.25 11.312C1.25 9.938 1.812 9.75 3.188 9.75Z" /><path d="M11.312 9.75L12.812 9.75C14.188 9.75 14.75 9.938 14.75 11.312L14.75 12.812C14.75 14.188 14.188 14.75 12.812 14.75L11.312 14.75C9.938 14.75 9.75 14.188 9.75 12.812L9.75 11.312C9.75 9.938 9.938 9.75 11.312 9.75Z" /></g>"##,
    ),
    (
        "actions",
        "view-list-bullet",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.75 2.5H14M5.75 8H14M5.75 13.5H14" /></g><circle cx="2.25" cy="2.5" r="1" fill="#2e3436" /><circle cx="2.25" cy="8" r="1" fill="#2e3436" /><circle cx="2.25" cy="13.5" r="1" fill="#2e3436" />"##,
    ),
    (
        "actions",
        "view-list",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 2.5H14.75M1.25 8H14.75M1.25 13.5H14.75" /></g>"##,
    ),
    (
        "actions",
        "view-paged",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.486 1.5L11.514 1.5C13.344 1.5 13.75 1.819 13.75 3.649L13.75 12.351C13.75 14.181 13.344 14.5 11.514 14.5L4.486 14.5C2.656 14.5 2.25 14.181 2.25 12.351L2.25 3.649C2.25 1.819 2.656 1.5 4.486 1.5Z" /><path d="M5 5H11M5 8.5H11M5 12H8.5" /></g>"##,
    ),
    (
        "actions",
        "view-dual",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.762 2.75L5.678 2.75C6.866 2.75 7.25 3.194 7.25 4.382L7.25 11.618C7.25 12.806 6.866 13.25 5.678 13.25L2.762 13.25C1.574 13.25 1.25 12.806 1.25 11.618L1.25 4.382C1.25 3.194 1.574 2.75 2.762 2.75Z" /><path d="M10.322 2.75L13.238 2.75C14.426 2.75 14.75 3.194 14.75 4.382L14.75 11.618C14.75 12.806 14.426 13.25 13.238 13.25L10.322 13.25C9.134 13.25 8.75 12.806 8.75 11.618L8.75 4.382C8.75 3.194 9.134 2.75 10.322 2.75Z" /></g>"##,
    ),
    (
        "actions",
        "view-fullscreen",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 5.5V2.75A1.5 1.5 0 0 1 2.75 1.25H5.5M10.5 1.25H13.25A1.5 1.5 0 0 1 14.75 2.75V5.5M14.75 10.5V13.25A1.5 1.5 0 0 1 13.25 14.75H10.5M5.5 14.75H2.75A1.5 1.5 0 0 1 1.25 13.25V10.5" /></g>"##,
    ),
    (
        "actions",
        "view-refresh",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M14 8A6 6 0 1 1 12.24 3.76" /><path d="M12.25 1.25V3.75H9.75" /></g>"##,
    ),
    (
        "actions",
        "view-pin",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5 1.25H11M6 1.25V6L3.5 9.75H12.5L10 6V1.25M8 9.75V14.75" /></g>"##,
    ),
    (
        "actions",
        "view-reveal",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 8S3.5 3 8 3S14.75 8 14.75 8S12.5 13 8 13S1.25 8 1.25 8Z" /><circle cx="8" cy="8" r="2" /></g>"##,
    ),
    (
        "actions",
        "view-conceal",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 6.25C3.5 9 5.5 10.25 8 10.25S12.5 9 14.5 6.25" /><path d="M8 10.25V12.5M4.35 8.95L3 11M11.65 8.95L13 11" /></g>"##,
    ),
    (
        "actions",
        "zoom-fit-best",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 5.5V2.75A1.5 1.5 0 0 1 2.75 1.25H5.5M10.5 1.25H13.25A1.5 1.5 0 0 1 14.75 2.75V5.5M14.75 10.5V13.25A1.5 1.5 0 0 1 13.25 14.75H10.5M5.5 14.75H2.75A1.5 1.5 0 0 1 1.25 13.25V10.5" /><path d="M6.5 5.25L9.5 5.25C10.525 5.25 10.75 5.475 10.75 6.5L10.75 9.5C10.75 10.525 10.525 10.75 9.5 10.75L6.5 10.75C5.475 10.75 5.25 10.525 5.25 9.5L5.25 6.5C5.25 5.475 5.475 5.25 6.5 5.25Z" /></g>"##,
    ),
    (
        "actions",
        "sidebar-show",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.518 2.25L12.482 2.25C14.253 2.25 14.75 2.827 14.75 4.598L14.75 11.402C14.75 13.173 14.253 13.75 12.482 13.75L3.518 13.75C1.747 13.75 1.25 13.173 1.25 11.402L1.25 4.598C1.25 2.827 1.747 2.25 3.518 2.25Z" /><path d="M5.75 2.25V13.75" /></g>"##,
    ),
    (
        "actions",
        "sidebar-show-right",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.518 2.25L12.482 2.25C14.253 2.25 14.75 2.827 14.75 4.598L14.75 11.402C14.75 13.173 14.253 13.75 12.482 13.75L3.518 13.75C1.747 13.75 1.25 13.173 1.25 11.402L1.25 4.598C1.25 2.827 1.747 2.25 3.518 2.25Z" /><path d="M10.25 2.25V13.75" /></g>"##,
    ),
    (
        "actions",
        "focus-windows",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.518 2.25L12.482 2.25C14.253 2.25 14.75 2.827 14.75 4.598L14.75 11.402C14.75 13.173 14.253 13.75 12.482 13.75L3.518 13.75C1.747 13.75 1.25 13.173 1.25 11.402L1.25 4.598C1.25 2.827 1.747 2.25 3.518 2.25Z" /><path d="M5.894 5.75L10.106 5.75C10.992 5.75 11 5.818 11 6.704L11 9.296C11 10.182 10.992 10.25 10.106 10.25L5.894 10.25C5.008 10.25 5 10.182 5 9.296L5 6.704C5 5.818 5.008 5.75 5.894 5.75Z" /></g>"##,
    ),
    (
        "actions",
        "format-indent-more",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 1.25H14.75M7.5 5.75H14.75M7.5 10.25H14.75M1.25 14.75H14.75M1.25 5.5L4 8L1.25 10.5" /></g>"##,
    ),
    (
        "actions",
        "format-justify-center",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 1.25H14.75M3.75 5.75H12.25M1.25 10.25H14.75M3.75 14.75H12.25" /></g>"##,
    ),
    (
        "actions",
        "system-run",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13.065 6.702L14.719 6.933L14.719 9.067L13.065 9.298L12.5 10.669L13.505 11.998L11.998 13.505L10.669 12.5L9.298 13.065L9.067 14.719L6.933 14.719L6.702 13.065L5.331 12.5L4.002 13.505L2.495 11.998L3.5 10.669L2.935 9.298L1.281 9.067L1.281 6.933L2.935 6.702L3.5 5.331L2.495 4.002L4.002 2.495L5.331 3.5L6.702 2.935L6.933 1.281L9.067 1.281L9.298 2.935L10.669 3.5L11.998 2.495L13.505 4.002L12.5 5.331Z" /><circle cx="8" cy="8" r="2" /></g>"##,
    ),
    (
        "actions",
        "system-lock-screen",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 7.25L11.5 7.25C13.13 7.25 13.75 7.566 13.75 9L13.75 12.5C13.75 14.304 13.13 14.75 11.5 14.75L4.5 14.75C2.87 14.75 2.25 14.304 2.25 12.5L2.25 9C2.25 7.566 2.87 7.25 4.5 7.25Z" /><path d="M4.75 7.25V4.5A3.228 3.228 0 0 1 11.25 4.5V7.25" /></g>"##,
    ),
    (
        "actions",
        "system-log-out",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.75 1.25H2.75A1.5 1.5 0 0 0 1.25 2.75V13.25A1.5 1.5 0 0 0 2.75 14.75H5.75M6.25 8H14.75M11 4.75L14.75 8L11 11.25" /></g>"##,
    ),
    (
        "actions",
        "system-reboot",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 8A6 6 0 1 0 3.76 3.76" /><path d="M3.75 1.25V3.75H6.25" /></g>"##,
    ),
    (
        "actions",
        "system-shutdown",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2V8M4.197 4.25A5.593 5.593 0 1 0 11.803 4.25" /></g>"##,
    ),
    (
        "actions",
        "user-bookmarks",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.25 1.25H12.75V14.75L8 11.25L3.25 14.75Z" /></g>"##,
    ),
    (
        "actions",
        "media-playback-start",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4 2.25V13.75L13.5 8Z" /></g>"##,
    ),
    (
        "actions",
        "media-playback-pause",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.75 2.5V13.5M11.25 2.5V13.5" /></g>"##,
    ),
    (
        "actions",
        "media-playback-stop",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.312 2.75L10.688 2.75C12.737 2.75 13.25 3.263 13.25 5.312L13.25 10.688C13.25 12.737 12.737 13.25 10.688 13.25L5.312 13.25C3.263 13.25 2.75 12.737 2.75 10.688L2.75 5.312C2.75 3.263 3.263 2.75 5.312 2.75Z" /></g>"##,
    ),
    (
        "actions",
        "media-record",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="5.5" /></g><circle cx="8" cy="8" r="2.25" fill="#2e3436" />"##,
    ),
    (
        "actions",
        "media-skip-forward",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.25 2.75V13.25L10.25 8ZM13.75 2.75V13.25" /></g>"##,
    ),
    (
        "actions",
        "media-skip-backward",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13.75 2.75V13.25L5.75 8ZM2.25 2.75V13.25" /></g>"##,
    ),
    (
        "actions",
        "media-playlist-repeat",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.75 7.5V5.75A2.5 2 0 0 1 4.25 3.75H14.25M11.75 1.25L14.25 3.75L11.75 5.75M14.25 8.5V10.25A2.5 2 0 0 1 11.75 12.25H1.75M4.25 14.75L1.75 12.25L4.25 10.25" /></g>"##,
    ),
    (
        "actions",
        "media-playlist-repeat-song",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.75 7.5V5.75A2.5 2 0 0 1 4.25 3.75H14.25M11.75 1.25L14.25 3.75L11.75 5.75M14.25 8.5V10.25A2.5 2 0 0 1 11.75 12.25H1.75M4.25 14.75L1.75 12.25L4.25 10.25" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M7.25 7.25L8.4 6.25V9.75" /></g>"##,
    ),
    (
        "actions",
        "media-playlist-shuffle",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 3.25H3.25C7.75 3.25 8.25 12.75 12.75 12.75H14.75M1.25 12.75H3.25C4.438 12.75 5.312 12.125 6 11.188M10 4.812C10.688 3.875 11.562 3.25 12.75 3.25H14.75M12.75 1.25L14.75 3.25L12.75 5.25M12.75 10.75L14.75 12.75L12.75 14.75" /></g>"##,
    ),
    (
        "actions",
        "call-start",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.25 1.75C2.75 1.75 1.75 2.75 1.75 4.25C1.75 9.75 6.25 14.25 11.75 14.25C13.25 14.25 14.25 13.25 14.25 11.75V10.5L11 9.5L9.75 11A8.2 8.2 0 0 1 5 6.25L6.5 5L5.5 1.75Z" /></g>"##,
    ),
    (
        "actions",
        "call-stop",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 8.5C5 4.25 11 4.25 14.75 8.5L14 10.5L10.75 10L10.25 8.5A6.457 6.457 0 0 0 5.75 8.5L5.25 10L2 10.5Z" /></g>"##,
    ),
    (
        "actions",
        "input-dialpad",
        r##"<circle cx="3.5" cy="2" r="1.0" fill="#2e3436" /><circle cx="8" cy="2" r="1.0" fill="#2e3436" /><circle cx="12.5" cy="2" r="1.0" fill="#2e3436" /><circle cx="3.5" cy="6" r="1.0" fill="#2e3436" /><circle cx="8" cy="6" r="1.0" fill="#2e3436" /><circle cx="12.5" cy="6" r="1.0" fill="#2e3436" /><circle cx="3.5" cy="10" r="1.0" fill="#2e3436" /><circle cx="8" cy="10" r="1.0" fill="#2e3436" /><circle cx="12.5" cy="10" r="1.0" fill="#2e3436" /><circle cx="8" cy="14" r="1.0" fill="#2e3436" />"##,
    ),
    (
        "actions",
        "insert-link",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6.25 9.75L9.75 6.25M4.75 6.25L2.5 8.5A3.125 3.125 0 0 0 7 13L8.75 10.75M11.25 9.75L13.5 7.5A3.125 3.125 0 0 0 9 3L7.25 5.25" /></g>"##,
    ),
    (
        "actions",
        "insert-text",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 2H13.5M8 2V14M5.25 14H10.75" /></g>"##,
    ),
    (
        "actions",
        "send-to",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 6.75L14.5 1.75L10.75 14.5L7.5 9.25Z" /><path d="M14.5 1.75L7.5 9.25" /></g>"##,
    ),
    (
        "actions",
        "camera-switch",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 5.75A1.5 2 0 0 1 2.75 3.75H4.25L5.75 2.25H10.25L11.75 3.75H13.25A1.5 2 0 0 1 14.75 5.75V12.25A1.5 1.5 0 0 1 13.25 13.75H2.75A1.5 1.5 0 0 1 1.25 12.25Z" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 7.75A3 2.5 0 0 1 10.5 7.75M9.25 7.75H10.5V6.5M10.5 9.75A3 2.5 0 0 1 5.5 9.75M6.75 9.75H5.5V11" /></g>"##,
    ),
    (
        "actions",
        "external-link",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M7.25 3.25H3.5A1.75 1.75 0 0 0 1.75 5V12.5A1.75 1.75 0 0 0 3.5 14.25H11A1.75 1.75 0 0 0 12.75 12.5V8.75" /><path d="M8.25 7.75L14.25 1.75M10.25 1.75H14.25V5.75" /></g>"##,
    ),
    (
        "actions",
        "action-unavailable",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><path d="M3.25 3.25L12.75 12.75" /></g>"##,
    ),
    (
        "actions",
        "process-stop",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.25 1.25H10.75L14.75 5.25V10.75L10.75 14.75H5.25L1.25 10.75V5.25Z" /><path d="M5.75 5.75L10.25 10.25M10.25 5.75L5.75 10.25" /></g>"##,
    ),
    (
        "actions",
        "view-restore",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 1.25V4A1.5 1.5 0 0 1 4 5.5H1.25M14.75 5.5H12A1.5 1.5 0 0 1 10.5 4V1.25M10.5 14.75V12A1.5 1.5 0 0 1 12 10.5H14.75M1.25 10.5H4A1.5 1.5 0 0 1 5.5 12V14.75" /></g>"##,
    ),
    (
        "actions",
        "edit-find-replace",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="5.25" cy="5.25" r="3.75" /><path d="M7.9 7.9L9.75 9.75" /><path d="M14.5 6.5V11A1.75 1.75 0 0 1 12.75 12.75H6.25M8.25 11L6.25 12.75L8.25 14.5" /></g>"##,
    ),
    (
        "actions",
        "media-eject",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.75L14.25 9.5H1.75ZM2 13.25H14" /></g>"##,
    ),
    (
        "actions",
        "document-new",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M7.5 14.75H2.25V1.25H8.25L12.25 5.25V8.25M8.25 1.25V5.25H12.25" /><path d="M12.25 10.25V14.75M10 12.5H14.5" /></g>"##,
    ),
    (
        "actions",
        "edit-cut",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="4.25" cy="12.25" r="2.25" /><circle cx="11.75" cy="12.25" r="2.25" /><path d="M5.85 10.65L12.25 2M10.15 10.65L3.75 2" /></g>"##,
    ),
    (
        "actions",
        "folder-new",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 4.25A1.5 1.5 0 0 1 3 2.75H6.5L8 4.25H13A1.5 2 0 0 1 14.5 6.25V12.75A1.5 1.5 0 0 1 13 14.25H3A1.5 1.5 0 0 1 1.5 12.75Z" /><path d="M8 7V11.5M5.75 9.25H10.25" /></g>"##,
    ),
    (
        "actions",
        "go-jump",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 13.5V7.25A4.75 4.75 0 0 1 11.5 7.25V12.5M8.5 9.5L11.5 12.5L14.5 9.5" /></g>"##,
    ),
    (
        "actions",
        "media-view-subtitles",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.188 2.75L12.812 2.75C14.188 2.75 14.75 3.062 14.75 4.438L14.75 11.562C14.75 12.938 14.188 13.25 12.812 13.25L3.188 13.25C1.812 13.25 1.25 12.938 1.25 11.562L1.25 4.438C1.25 3.062 1.812 2.75 3.188 2.75Z" /><path d="M4.25 7.75H11.75M5.25 10.5H10.75" /></g>"##,
    ),
    (
        "actions",
        "zoom-in",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="6.75" cy="6.75" r="5.25" /><path d="M10.75 10.75L14.5 14.5M6.75 4.75V8.75M4.75 6.75H8.75" /></g>"##,
    ),
    (
        "actions",
        "zoom-out",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="6.75" cy="6.75" r="5.25" /><path d="M10.75 10.75L14.5 14.5M4.75 6.75H8.75" /></g>"##,
    ),
    (
        "status",
        "audio-volume-muted",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 6.25V9.75H3.5L6 12.25V3.75L3.5 6.25Z" /><path d="M9.75 5.75L14.25 10.25M14.25 5.75L9.75 10.25" /></g>"##,
    ),
    (
        "status",
        "audio-volume-low",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 6.25V9.75H3.5L6 12.25V3.75L3.5 6.25Z" /><path d="M8.1 6.25A2.75 2.75 0 0 1 8.1 9.75" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M10.1 4.1A5.65 5.65 0 0 1 10.1 11.9" /><path d="M11.95 1.85A8.55 8.55 0 0 1 11.95 14.15" /></g>"##,
    ),
    (
        "status",
        "audio-volume-medium",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 6.25V9.75H3.5L6 12.25V3.75L3.5 6.25Z" /><path d="M8.1 6.25A2.75 2.75 0 0 1 8.1 9.75" /><path d="M10.1 4.1A5.65 5.65 0 0 1 10.1 11.9" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M11.95 1.85A8.55 8.55 0 0 1 11.95 14.15" /></g>"##,
    ),
    (
        "status",
        "audio-volume-high",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 6.25V9.75H3.5L6 12.25V3.75L3.5 6.25Z" /><path d="M8.1 6.25A2.75 2.75 0 0 1 8.1 9.75" /><path d="M10.1 4.1A5.65 5.65 0 0 1 10.1 11.9" /><path d="M11.95 1.85A8.55 8.55 0 0 1 11.95 14.15" /></g>"##,
    ),
    (
        "status",
        "microphone-disabled",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6.25 1.25C7.621 1.25 8 1.629 8 3L8 6.5C8 7.871 7.621 8.25 6.25 8.25C4.879 8.25 4.5 7.871 4.5 6.5L4.5 3C4.5 1.629 4.879 1.25 6.25 1.25Z" /><path d="M2 7.25A4.25 4.25 0 0 0 10.5 7.25M6.25 11.5V14.5" /><path d="M11.25 10.75L14.5 14M14.5 10.75L11.25 14" /></g>"##,
    ),
    (
        "status",
        "camera-disabled",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8.5 13.75H2.75A1.5 1.5 0 0 1 1.25 12.25V5.75A1.5 2 0 0 1 2.75 3.75H4.25L5.75 2.25H10.25L11.75 3.75H13.25A1.5 2 0 0 1 14.75 5.75V7.75" /><circle cx="7.5" cy="8.5" r="2" /><path d="M11.25 10.75L14.5 14M14.5 10.75L11.25 14" /></g>"##,
    ),
    (
        "status",
        "camera-flash",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M9.25 1.25L3.25 9H8L6.75 14.75L12.75 7H8Z" /></g>"##,
    ),
    (
        "status",
        "camera-flash-auto",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M7.5 1.25L2 8.75H6.25L5.25 14.75L10.75 7.25H6.5Z" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M10.5 14.5L12.5 9.75L14.5 14.5M11.15 13.25H13.85" /></g>"##,
    ),
    (
        "status",
        "camera-flash-off",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M7.5 1.25L2 8.75H6.25L5.25 14.75L10.75 7.25H6.5Z" /><path d="M11 10.75L14.5 14.25M14.5 10.75L11 14.25" /></g>"##,
    ),
    (
        "status",
        "bluetooth",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.75 4.25L11.25 11.25L8 14.5V1.5L11.25 4.75L4.75 11.75" /></g>"##,
    ),
    (
        "status",
        "bluetooth-active",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.75 4.25L11.25 11.25L8 14.5V1.5L11.25 4.75L4.75 11.75" /></g><circle cx="2.25" cy="8" r="0.9" fill="#2e3436" /><circle cx="13.75" cy="8" r="0.9" fill="#2e3436" />"##,
    ),
    (
        "status",
        "bluetooth-disabled",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 4.25L9 11.25L6 14.5V1.5L9 4.75L3 11.75" /><path d="M11.25 10.75L14.5 14M14.5 10.75L11.25 14" /></g>"##,
    ),
    (
        "status",
        "network-wireless",
        r##"<circle cx="8" cy="13.5" r="1.05" fill="#2e3436" /><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.7 11.15A3.25 3.25 0 0 1 10.3 11.15" /><path d="M3.45 8.85A6.45 6.45 0 0 1 12.55 8.85" /><path d="M1.25 6.65A9.6 9.6 0 0 1 14.75 6.65" /></g>"##,
    ),
    (
        "status",
        "network-wireless-signal-excellent",
        r##"<circle cx="8" cy="13.5" r="1.05" fill="#2e3436" /><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.7 11.15A3.25 3.25 0 0 1 10.3 11.15" /><path d="M3.45 8.85A6.45 6.45 0 0 1 12.55 8.85" /><path d="M1.25 6.65A9.6 9.6 0 0 1 14.75 6.65" /></g>"##,
    ),
    (
        "status",
        "network-wireless-signal-good",
        r##"<circle cx="8" cy="13.5" r="1.05" fill="#2e3436" /><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.7 11.15A3.25 3.25 0 0 1 10.3 11.15" /><path d="M3.45 8.85A6.45 6.45 0 0 1 12.55 8.85" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M1.25 6.65A9.6 9.6 0 0 1 14.75 6.65" /></g>"##,
    ),
    (
        "status",
        "network-wireless-signal-ok",
        r##"<circle cx="8" cy="13.5" r="1.05" fill="#2e3436" /><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.7 11.15A3.25 3.25 0 0 1 10.3 11.15" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M3.45 8.85A6.45 6.45 0 0 1 12.55 8.85" /><path d="M1.25 6.65A9.6 9.6 0 0 1 14.75 6.65" /></g>"##,
    ),
    (
        "status",
        "network-wireless-signal-weak",
        r##"<circle cx="8" cy="13.5" r="1.05" fill="#2e3436" /><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M5.7 11.15A3.25 3.25 0 0 1 10.3 11.15" /><path d="M3.45 8.85A6.45 6.45 0 0 1 12.55 8.85" /><path d="M1.25 6.65A9.6 9.6 0 0 1 14.75 6.65" /></g>"##,
    ),
    (
        "status",
        "network-wireless-signal-none",
        r##"<circle cx="8" cy="13.5" r="1.05" fill="#2e3436" opacity=".3" /><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M5.7 11.15A3.25 3.25 0 0 1 10.3 11.15" /><path d="M3.45 8.85A6.45 6.45 0 0 1 12.55 8.85" /><path d="M1.25 6.65A9.6 9.6 0 0 1 14.75 6.65" /></g>"##,
    ),
    (
        "status",
        "network-wireless-offline",
        r##"<circle cx="7.5" cy="13.25" r="1.05" fill="#2e3436" opacity=".3" /><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M5.4 10.75A3.05 3.05 0 0 1 9.6 10.75" /><path d="M3.25 8.35A6.15 6.15 0 0 1 11.75 8.35" /><path d="M1.25 6.05A9.2 9.2 0 0 1 13.75 6.05" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M11.5 11.25L14.5 14.25M14.5 11.25L11.5 14.25" /></g>"##,
    ),
    (
        "status",
        "network-wireless-disabled",
        r##"<circle cx="7.5" cy="13.25" r="1.05" fill="#2e3436" /><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.4 10.75A3.05 3.05 0 0 1 9.6 10.75" /><path d="M3.25 8.35A6.15 6.15 0 0 1 11.75 8.35" /><path d="M1.25 6.05A9.2 9.2 0 0 1 13.75 6.05" /><path d="M11.5 11.25L14.5 14.25M14.5 11.25L11.5 14.25" /></g>"##,
    ),
    (
        "status",
        "network-wireless-encrypted",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 4.05A9.72 9.72 0 0 1 14.75 4.05M3.572 6.65A6.48 6.48 0 0 1 12.428 6.65" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M6.6 10.75V9.5A1.4 1.4 0 0 1 9.4 9.5V10.75" /></g><path d="M6.4 10.75L9.6 10.75C10.305 10.75 10.5 10.945 10.5 11.65L10.5 13.85C10.5 14.555 10.305 14.75 9.6 14.75L6.4 14.75C5.695 14.75 5.5 14.555 5.5 13.85L5.5 11.65C5.5 10.945 5.695 10.75 6.4 10.75Z" fill="#2e3436" />"##,
    ),
    (
        "status",
        "network-cellular-signal-excellent",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 14.25V11.75" /><path d="M5.746 14.25V8.5" /><path d="M10.254 14.25V5.25" /><path d="M14.75 14.25V1.75" /></g>"##,
    ),
    (
        "status",
        "network-cellular-signal-good",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 14.25V11.75" /><path d="M5.746 14.25V8.5" /><path d="M10.254 14.25V5.25" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M14.75 14.25V1.75" /></g>"##,
    ),
    (
        "status",
        "network-cellular-signal-ok",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 14.25V11.75" /><path d="M5.746 14.25V8.5" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M10.254 14.25V5.25" /><path d="M14.75 14.25V1.75" /></g>"##,
    ),
    (
        "status",
        "network-cellular-signal-weak",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 14.25V11.75" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M5.746 14.25V8.5" /><path d="M10.254 14.25V5.25" /><path d="M14.75 14.25V1.75" /></g>"##,
    ),
    (
        "status",
        "network-cellular-signal-none",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M1.25 14.25V11.75" /><path d="M5.746 14.25V8.5" /><path d="M10.254 14.25V5.25" /><path d="M14.75 14.25V1.75" /></g>"##,
    ),
    (
        "status",
        "network-cellular-connected",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 14.25V11.75" /><path d="M5.746 14.25V8.5" /><path d="M10.254 14.25V5.25" /><path d="M14.75 14.25V1.75" /></g>"##,
    ),
    (
        "status",
        "network-cellular-offline",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M1.25 14.25V11.75" /><path d="M5.746 14.25V8.5" /><path d="M10.254 14.25V5.25" /><path d="M14.75 14.25V1.75" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.5 2L5 5.5M5 2L1.5 5.5" /></g>"##,
    ),
    (
        "status",
        "network-cellular-disabled",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 14.25V11.75" /><path d="M5.746 14.25V8.5" /><path d="M10.254 14.25V5.25" /><path d="M14.75 14.25V1.75" /><path d="M1.5 2L5 5.5M5 2L1.5 5.5" /></g>"##,
    ),
    (
        "status",
        "network-wired",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.75 4.1V2.15A0.9 0.9 0 0 1 6.65 1.25H9.35A0.9 0.9 0 0 1 10.25 2.15V4.1A0.9 0.9 0 0 1 9.35 5H6.65A0.9 0.9 0 0 1 5.75 4.1Z" /><path d="M2.4 14.75A0.9 0.9 0 0 1 1.5 13.85V11.9A0.9 0.9 0 0 1 2.4 11H5.1A0.9 0.9 0 0 1 6 11.9V13.85A0.9 0.9 0 0 1 5.1 14.75Z" /><path d="M10.9 11H13.6A0.9 0.9 0 0 1 14.5 11.9V13.85A0.9 0.9 0 0 1 13.6 14.75H10.9A0.9 0.9 0 0 1 10 13.85V11.9A0.9 0.9 0 0 1 10.9 11Z" /><path d="M8 5V8M3.75 11V8H12.25V11" /></g>"##,
    ),
    (
        "status",
        "network-wired-disconnected",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.75 4.1V2.15A0.9 0.9 0 0 1 6.65 1.25H9.35A0.9 0.9 0 0 1 10.25 2.15V4.1A0.9 0.9 0 0 1 9.35 5H6.65A0.9 0.9 0 0 1 5.75 4.1Z" /><path d="M2.4 14.75A0.9 0.9 0 0 1 1.5 13.85V11.9A0.9 0.9 0 0 1 2.4 11H5.1A0.9 0.9 0 0 1 6 11.9V13.85A0.9 0.9 0 0 1 5.1 14.75Z" /><path d="M8 5V8M3.75 11V8H12.25V8.25" /><path d="M10.75 10.75L14.25 14.25M14.25 10.75L10.75 14.25" /></g>"##,
    ),
    (
        "status",
        "network-transmit",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 13.75V2.25M1.5 5.25L4.5 2.25L7.5 5.25M11.5 2.25V13.75M8.5 10.75L11.5 13.75L14.5 10.75" /></g>"##,
    ),
    (
        "status",
        "network-vpn",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25L13.5 3V7.75C13.5 10.75 11.132 13.238 8 14.75C4.868 13.238 2.5 10.75 2.5 7.75V3Z" /><circle cx="8" cy="7" r="1.25" /><path d="M8 8.25V10.5" /></g>"##,
    ),
    (
        "status",
        "network-workgroup",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.75 4.1V2.15A0.9 0.9 0 0 1 6.65 1.25H9.35A0.9 0.9 0 0 1 10.25 2.15V4.1A0.9 0.9 0 0 1 9.35 5H6.65A0.9 0.9 0 0 1 5.75 4.1Z" /><path d="M2.4 14.75A0.9 0.9 0 0 1 1.5 13.85V11.9A0.9 0.9 0 0 1 2.4 11H5.1A0.9 0.9 0 0 1 6 11.9V13.85A0.9 0.9 0 0 1 5.1 14.75Z" /><path d="M10.9 11H13.6A0.9 0.9 0 0 1 14.5 11.9V13.85A0.9 0.9 0 0 1 13.6 14.75H10.9A0.9 0.9 0 0 1 10 13.85V11.9A0.9 0.9 0 0 1 10.9 11Z" /><path d="M8 5V8M3.75 11V8H12.25V11" /></g>"##,
    ),
    (
        "status",
        "airplane-mode",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25C8.773 1.25 9.25 2 9.25 3V6.5L14.25 9.25V11.25L9.25 9.5V12.25L11.25 13.359V14.25L8 13.75L4.75 14.25V13.359L6.75 12.25V9.5L1.75 11.25V9.25L6.75 6.5V3C6.75 2 7.226 1.25 8 1.25Z" /></g>"##,
    ),
    (
        "status",
        "night-light",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M14.25 10.25A6.592 6.592 0 0 1 5.75 1.75A6.592 6.592 0 1 0 14.25 10.25Z" /></g><path d="M12.75 0.75L13.3 1.95L14.5 2.5L13.3 3.05L12.75 4.25L12.2 3.05L11 2.5L12.2 1.95Z" fill="#2e3436" />"##,
    ),
    (
        "status",
        "weather-clear",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="2.5" /><path d="M13.75 8L14.75 8" /><path d="M12.007 12.007L12.774 12.774" /><path d="M8 13.75L8 14.75" /><path d="M3.993 12.007L3.226 12.774" /><path d="M2.25 8L1.25 8" /><path d="M3.993 3.993L3.226 3.226" /><path d="M8 2.25L8 1.25" /><path d="M12.007 3.993L12.774 3.226" /></g>"##,
    ),
    (
        "status",
        "weather-clear-night",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M14.75 10.25A6.875 6.875 0 0 1 5.75 1.25A6.875 6.875 0 1 0 14.75 10.25Z" /></g>"##,
    ),
    (
        "status",
        "weather-few-clouds",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 9.05A1.95 1.95 0 1 1 8.18 6.97" /><path d="M2 7.25H1.3M3.25 4.25L2.75 3.75M6.25 3V2.3M9.25 4.25L9.75 3.75" /><path d="M5.5 14.25H12.1A2.5 2.5 0 0 0 12.53 9.29A3.4 3.4 0 0 0 5.97 9.3A2.5 2.5 0 0 0 5.5 14.25Z" /></g>"##,
    ),
    (
        "status",
        "weather-fog",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.25 8.5H11.75A2 2 0 0 0 11.18 4.58A3.25 3.25 0 0 0 4.82 4.58A2 2 0 0 0 4.25 8.5Z" /><path d="M1.75 11.35H12.5M3.5 14.15H14.25" /></g>"##,
    ),
    (
        "status",
        "notifications-disabled",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M11.25 7.75V6.5A4.25 4.25 0 0 0 2.75 6.5V9.75L1.5 11.75H8.5M5.75 14.5H8.25" /><path d="M11.25 10.75L14.5 14M14.5 10.75L11.25 14" /></g>"##,
    ),
    (
        "status",
        "rotation-allowed",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 5.75A6.385 6.385 0 0 1 13.595 4.75M14 10.25A6.385 6.385 0 0 1 2.405 11.25" /><path d="M13.595 1.5V4.75H10.25M2.405 14.5V11.25H5.75" /></g>"##,
    ),
    (
        "status",
        "rotation-locked",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.818 5.991A6.5 6.5 0 0 1 13.512 4.556M14.182 10.009A6.5 6.5 0 0 1 2.488 11.444" /><path d="M13.512 2V4.556H11.25M2.488 14V11.444H4.75" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M6.75 7.75V6.55A1.25 1.25 0 0 1 9.25 6.55V7.75" /></g><path d="M6.6 7.75L9.4 7.75C9.987 7.75 10.15 7.913 10.15 8.5L10.15 10.2C10.15 10.787 9.987 10.95 9.4 10.95L6.6 10.95C6.013 10.95 5.85 10.787 5.85 10.2L5.85 8.5C5.85 7.913 6.013 7.75 6.6 7.75Z" fill="#2e3436" />"##,
    ),
    (
        "status",
        "image-missing",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8.5 13.25H3.188C1.812 13.25 1.25 12.938 1.25 11.562V4.438C1.25 3.062 1.812 2.75 3.188 2.75H12.812C14.188 2.75 14.75 3.062 14.75 4.438V7.75" /><path d="M1.25 11.25L5.25 7.75L8.25 10.75" /><path d="M11.25 10.75L14.5 14M14.5 10.75L11.25 14" /></g><circle cx="10.5" cy="6" r="0.85" fill="#2e3436" />"##,
    ),
    (
        "status",
        "dialog-information",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><path d="M8 7.75V11.5" /></g><circle cx="8" cy="4.5" r="0.85" fill="#2e3436" />"##,
    ),
    (
        "status",
        "dialog-warning",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25L14.75 14.75H1.25Z" /><path d="M8 6.25V9.5" /></g><circle cx="8" cy="12.25" r="0.85" fill="#2e3436" />"##,
    ),
    (
        "status",
        "dialog-error",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><path d="M5.535 5.535L10.465 10.465M10.465 5.535L5.535 10.465" /></g>"##,
    ),
    (
        "status",
        "caps-lock",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25L14 7.5H10.75V11.25H5.25V7.5H2ZM5.25 14.5H10.75" /></g>"##,
    ),
    (
        "status",
        "changes-prevent",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 7.25L11.5 7.25C13.13 7.25 13.75 7.566 13.75 9L13.75 12.5C13.75 14.304 13.13 14.75 11.5 14.75L4.5 14.75C2.87 14.75 2.25 14.304 2.25 12.5L2.25 9C2.25 7.566 2.87 7.25 4.5 7.25Z" /><path d="M4.75 7.25V4.5A3.228 3.228 0 0 1 11.25 4.5V7.25" /></g>"##,
    ),
    (
        "status",
        "changes-allow",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5 7.25L11 7.25C12.693 7.25 13.25 7.603 13.25 9L13.25 12.5C13.25 13.767 12.693 14.25 11 14.25L5 14.25C3.307 14.25 2.75 13.767 2.75 12.5L2.75 9C2.75 7.603 3.307 7.25 5 7.25Z" /><path d="M5.25 7.25V5A2.953 2.953 0 0 1 10.792 3.812" /></g>"##,
    ),
    (
        "status",
        "security-high",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 1.25L13.5 3V7.75C13.5 10.75 11.132 13.238 8 14.75C4.868 13.238 2.5 10.75 2.5 7.75V3Z" /><path d="M5.75 7.75L7.25 9.25L10.25 6.25" /></g>"##,
    ),
    (
        "status",
        "power-profile-performance",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.269 13.339A6.689 6.689 0 1 1 12.731 13.339" /><path d="M8 8.5L10.578 6.03" /></g><circle cx="8" cy="8.5" r="1.25" fill="#2e3436" />"##,
    ),
    (
        "status",
        "power-profile-balanced",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.269 13.339A6.689 6.689 0 1 1 12.731 13.339" /><path d="M8 8.5V5" /></g><circle cx="8" cy="8.5" r="1.25" fill="#2e3436" />"##,
    ),
    (
        "status",
        "power-profile-power-saver",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.269 13.339A6.689 6.689 0 1 1 12.731 13.339" /><path d="M8 8.5L5.422 6.03" /></g><circle cx="8" cy="8.5" r="1.25" fill="#2e3436" />"##,
    ),
    (
        "status",
        "battery-empty",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.50 3.75L10.25 3.75C12.01 3.75 12.50 4.24 12.50 6.00L12.50 10.00C12.50 11.76 12.01 12.25 10.25 12.25L3.50 12.25C1.74 12.25 1.25 11.76 1.25 10.00L1.25 6.00C1.25 4.24 1.74 3.75 3.50 3.75z"/><path d="M14.75 6.75v2.5"/></g><path d="M3.5 5.35L10.25 5.35C10.759 5.35 10.9 5.491 10.9 6L10.9 10C10.9 10.509 10.759 10.65 10.25 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436" fill-opacity=".3"/>"##,
    ),
    (
        "status",
        "battery-caution",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.50 3.75L10.25 3.75C12.01 3.75 12.50 4.24 12.50 6.00L12.50 10.00C12.50 11.76 12.01 12.25 10.25 12.25L3.50 12.25C1.74 12.25 1.25 11.76 1.25 10.00L1.25 6.00C1.25 4.24 1.74 3.75 3.50 3.75z"/><path d="M14.75 6.75v2.5"/></g><path d="M3.5 5.35L10.25 5.35C10.759 5.35 10.9 5.491 10.9 6L10.9 10C10.9 10.509 10.759 10.65 10.25 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436" fill-opacity=".3"/><path d="M3.5 5.35L3.85 5.35C4.359 5.35 4.5 5.491 4.5 6L4.5 10C4.5 10.509 4.359 10.65 3.85 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436"/>"##,
    ),
    (
        "status",
        "battery-low",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.50 3.75L10.25 3.75C12.01 3.75 12.50 4.24 12.50 6.00L12.50 10.00C12.50 11.76 12.01 12.25 10.25 12.25L3.50 12.25C1.74 12.25 1.25 11.76 1.25 10.00L1.25 6.00C1.25 4.24 1.74 3.75 3.50 3.75z"/><path d="M14.75 6.75v2.5"/></g><path d="M3.5 5.35L10.25 5.35C10.759 5.35 10.9 5.491 10.9 6L10.9 10C10.9 10.509 10.759 10.65 10.25 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436" fill-opacity=".3"/><path d="M3.5 5.35L5.4 5.35C5.909 5.35 6.05 5.491 6.05 6L6.05 10C6.05 10.509 5.909 10.65 5.4 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436"/>"##,
    ),
    (
        "status",
        "battery-good",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.50 3.75L10.25 3.75C12.01 3.75 12.50 4.24 12.50 6.00L12.50 10.00C12.50 11.76 12.01 12.25 10.25 12.25L3.50 12.25C1.74 12.25 1.25 11.76 1.25 10.00L1.25 6.00C1.25 4.24 1.74 3.75 3.50 3.75z"/><path d="M14.75 6.75v2.5"/></g><path d="M3.5 5.35L10.25 5.35C10.759 5.35 10.9 5.491 10.9 6L10.9 10C10.9 10.509 10.759 10.65 10.25 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436" fill-opacity=".3"/><path d="M3.5 5.35L7.8 5.35C8.309 5.35 8.45 5.491 8.45 6L8.45 10C8.45 10.509 8.309 10.65 7.8 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436"/>"##,
    ),
    (
        "status",
        "battery-full",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.50 3.75L10.25 3.75C12.01 3.75 12.50 4.24 12.50 6.00L12.50 10.00C12.50 11.76 12.01 12.25 10.25 12.25L3.50 12.25C1.74 12.25 1.25 11.76 1.25 10.00L1.25 6.00C1.25 4.24 1.74 3.75 3.50 3.75z"/><path d="M14.75 6.75v2.5"/></g><path d="M3.5 5.35L10.25 5.35C10.759 5.35 10.9 5.491 10.9 6L10.9 10C10.9 10.509 10.759 10.65 10.25 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436"/>"##,
    ),
    (
        "status",
        "battery-empty-charging",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 3.75L7.5 3.75C9.262 3.75 9.75 4.238 9.75 6L9.75 10C9.75 11.762 9.262 12.25 7.5 12.25L3.5 12.25C1.738 12.25 1.25 11.762 1.25 10L1.25 6C1.25 4.238 1.738 3.75 3.5 3.75Z"/></g><path d="M3.5 5.35L7.5 5.35C8.009 5.35 8.15 5.491 8.15 6L8.15 10C8.15 10.509 8.009 10.65 7.5 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436" fill-opacity=".3"/><path d="M13.85 3.25L11.5 8.35H13.4L12.65 12.75L15.25 7.65H13.35Z" fill="#2e3436"/>"##,
    ),
    (
        "status",
        "battery-caution-charging",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 3.75L7.5 3.75C9.262 3.75 9.75 4.238 9.75 6L9.75 10C9.75 11.762 9.262 12.25 7.5 12.25L3.5 12.25C1.738 12.25 1.25 11.762 1.25 10L1.25 6C1.25 4.238 1.738 3.75 3.5 3.75Z"/></g><path d="M3.5 5.35L7.5 5.35C8.009 5.35 8.15 5.491 8.15 6L8.15 10C8.15 10.509 8.009 10.65 7.5 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436" fill-opacity=".3"/><path d="M3.5 5.35L3.55 5.35C4.059 5.35 4.2 5.491 4.2 6L4.2 10C4.2 10.509 4.059 10.65 3.55 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436"/><path d="M13.85 3.25L11.5 8.35H13.4L12.65 12.75L15.25 7.65H13.35Z" fill="#2e3436"/>"##,
    ),
    (
        "status",
        "battery-low-charging",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 3.75L7.5 3.75C9.262 3.75 9.75 4.238 9.75 6L9.75 10C9.75 11.762 9.262 12.25 7.5 12.25L3.5 12.25C1.738 12.25 1.25 11.762 1.25 10L1.25 6C1.25 4.238 1.738 3.75 3.5 3.75Z"/></g><path d="M3.5 5.35L7.5 5.35C8.009 5.35 8.15 5.491 8.15 6L8.15 10C8.15 10.509 8.009 10.65 7.5 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436" fill-opacity=".3"/><path d="M3.5 5.35L4.6 5.35C5.109 5.35 5.25 5.491 5.25 6L5.25 10C5.25 10.509 5.109 10.65 4.6 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436"/><path d="M13.85 3.25L11.5 8.35H13.4L12.65 12.75L15.25 7.65H13.35Z" fill="#2e3436"/>"##,
    ),
    (
        "status",
        "battery-good-charging",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 3.75L7.5 3.75C9.262 3.75 9.75 4.238 9.75 6L9.75 10C9.75 11.762 9.262 12.25 7.5 12.25L3.5 12.25C1.738 12.25 1.25 11.762 1.25 10L1.25 6C1.25 4.238 1.738 3.75 3.5 3.75Z"/></g><path d="M3.5 5.35L7.5 5.35C8.009 5.35 8.15 5.491 8.15 6L8.15 10C8.15 10.509 8.009 10.65 7.5 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436" fill-opacity=".3"/><path d="M3.5 5.35L6.05 5.35C6.559 5.35 6.7 5.491 6.7 6L6.7 10C6.7 10.509 6.559 10.65 6.05 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436"/><path d="M13.85 3.25L11.5 8.35H13.4L12.65 12.75L15.25 7.65H13.35Z" fill="#2e3436"/>"##,
    ),
    (
        "status",
        "battery-full-charging",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 3.75L7.5 3.75C9.262 3.75 9.75 4.238 9.75 6L9.75 10C9.75 11.762 9.262 12.25 7.5 12.25L3.5 12.25C1.738 12.25 1.25 11.762 1.25 10L1.25 6C1.25 4.238 1.738 3.75 3.5 3.75Z"/></g><path d="M3.5 5.35L7.5 5.35C8.009 5.35 8.15 5.491 8.15 6L8.15 10C8.15 10.509 8.009 10.65 7.5 10.65L3.5 10.65C2.991 10.65 2.85 10.509 2.85 10L2.85 6C2.85 5.491 2.991 5.35 3.5 5.35Z" fill="#2e3436"/><path d="M13.85 3.25L11.5 8.35H13.4L12.65 12.75L15.25 7.65H13.35Z" fill="#2e3436"/>"##,
    ),
    (
        "status",
        "dialog-password",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="4.75" cy="8" r="3.25" /><path d="M8 8H14.5M11.5 8V10.75M14.25 8V10.25" /></g>"##,
    ),
    (
        "status",
        "starred",
        r##"<path d="M8 1.25L10.25 5.372L14.75 6.053L11.369 9.35L12.169 14L8 11.763L3.831 14L4.631 9.35L1.25 6.053L5.75 5.372Z" fill="#2e3436" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />"##,
    ),
    (
        "status",
        "display-brightness",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="3" /><path d="M14 8H14.75M12.24 12.24L12.77 12.77M8 14V14.75M3.76 12.24L3.23 12.77M2 8H1.25M3.76 3.76L3.23 3.23M8 2V1.25M12.24 3.76L12.77 3.23" /></g><path d="M8 5A3 3 0 0 1 8 11Z" fill="#2e3436" />"##,
    ),
    (
        "status",
        "mail-unread",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3.25L13 3.25C14.34 3.25 14.75 3.82 14.75 5.5L14.75 10.5C14.75 12.18 14.34 12.75 13 12.75L3 12.75C1.66 12.75 1.25 12.18 1.25 10.5L1.25 5.5C1.25 3.82 1.66 3.25 3 3.25Z" /><path d="M1.25 5L8 9L14.75 5" /></g>"##,
    ),
    (
        "categories",
        "preferences-desktop-appearance",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /></g><path d="M8 3.75A4.402 4.402 0 0 1 8 12.25Z" fill="#2e3436" />"##,
    ),
    (
        "categories",
        "preferences-desktop-locale",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><ellipse cx="8" cy="8" rx="2.75" ry="6.75" /><path d="M1.5 8H14.5" /></g>"##,
    ),
    (
        "categories",
        "preferences-desktop-remote-desktop",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.762 2.25L13.238 2.25C14.426 2.25 14.75 2.654 14.75 3.842L14.75 9.998C14.75 11.186 14.426 11.75 13.238 11.75L2.762 11.75C1.574 11.75 1.25 11.186 1.25 9.998L1.25 3.842C1.25 2.654 1.574 2.25 2.762 2.25Z" /><path d="M8 11.75V13.75M5.5 13.75H10.5" /><path d="M6.25 8.75L9.75 5.25M7 5.25H9.75V8" /></g>"##,
    ),
    (
        "categories",
        "preferences-desktop-screensaver",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.762 2.25L13.238 2.25C14.426 2.25 14.75 2.654 14.75 3.842L14.75 9.998C14.75 11.186 14.426 11.75 13.238 11.75L2.762 11.75C1.574 11.75 1.25 11.186 1.25 9.998L1.25 3.842C1.25 2.654 1.574 2.25 2.762 2.25Z" /><path d="M8 11.75V13.75M5.5 13.75H10.5" /></g><g transform="translate(8 7) scale(.42) translate(-8 -8)"><path d="M13.67 9.7A5.94 5.94 0 0 1 6.11 2.14A5.94 5.94 0 1 0 13.67 9.7Z" fill="#2e3436" /></g>"##,
    ),
    (
        "categories",
        "preferences-system-notifications",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 9.75V6.75A4.456 4.456 0 0 1 12.5 6.75V9.75L13.75 11.75H2.25ZM6.5 14.75H9.5" /></g>"##,
    ),
    (
        "categories",
        "preferences-system-privacy",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 8.5V3.5A1 1 0 0 1 6.5 3.5V7.25M6.5 7.25V2.25A1 1 0 0 1 8.5 2.25V7.25M8.5 7.25V2.75A1 1 0 0 1 10.5 2.75V7.5M10.5 7.5V4.5A1 1 0 0 1 12.5 4.5V10.25A4.25 4.25 0 0 1 8.25 14.5H7.25A4 4 0 0 1 3.75 12.5L2 9.25A1.15 1.15 0 0 1 4 8L4.5 8.75" /></g>"##,
    ),
    (
        "categories",
        "preferences-system",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13.065 6.702L14.719 6.933L14.719 9.067L13.065 9.298L12.5 10.669L13.505 11.998L11.998 13.505L10.669 12.5L9.298 13.065L9.067 14.719L6.933 14.719L6.702 13.065L5.331 12.5L4.002 13.505L2.495 11.998L3.5 10.669L2.935 9.298L1.281 9.067L1.281 6.933L2.935 6.702L3.5 5.331L2.495 4.002L4.002 2.495L5.331 3.5L6.702 2.935L6.933 1.281L9.067 1.281L9.298 2.935L10.669 3.5L11.998 2.495L13.505 4.002L12.5 5.331Z" /><circle cx="8" cy="8" r="2" /></g>"##,
    ),
    (
        "categories",
        "preferences-desktop-keyboard-shortcuts",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.938 1.25L11.062 1.25C13.8 1.25 14.75 2.2 14.75 4.938L14.75 11.062C14.75 13.8 13.8 14.75 11.062 14.75L4.938 14.75C2.2 14.75 1.25 13.8 1.25 11.062L1.25 4.938C1.25 2.2 2.2 1.25 4.938 1.25Z" /><path d="M1.25 10.75H14.75" /><path d="M5.5 7.5L8 5L10.5 7.5" /></g>"##,
    ),
    (
        "categories",
        "system-users",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="5.5" cy="4.75" r="2.1" /><path d="M1.25 13.75V12.75A4.25 3.75 0 0 1 9.75 12.75V13.75Z" /><circle cx="11.75" cy="5.25" r="1.65" /><path d="M11.25 9.25A3.5 3.5 0 0 1 14.75 12.75V13.5H12.5" /></g>"##,
    ),
    (
        "categories",
        "applications-graphics",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 1.5L8.25 7.75" /><path d="M8.25 7.75C6.75 6.75 4.5 7.5 4.25 9.75C4 11.75 3 13 1.5 13.75C4.5 14.5 7.75 13.5 8.75 11.25C9.5 9.5 9 8.25 8.25 7.75Z" /></g>"##,
    ),
    (
        "categories",
        "applications-engineering",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M11.44 2A4 4 0 0 0 6.45 7.21L2.2 11.46A1.66 1.66 0 0 0 4.54 13.8L8.79 9.55A4 4 0 0 0 14 4.56L12 6.56L9.44 4Z" /></g>"##,
    ),
    (
        "categories",
        "accessories-calculator",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.138 1.25L10.862 1.25C12.633 1.25 13.25 1.747 13.25 3.518L13.25 12.482C13.25 14.253 12.633 14.75 10.862 14.75L5.138 14.75C3.367 14.75 2.75 14.253 2.75 12.482L2.75 3.518C2.75 1.747 3.367 1.25 5.138 1.25Z" /><path d="M5.75 4.25H10.25" /></g><circle cx="6.25" cy="8.25" r="1" fill="#2e3436" /><circle cx="9.75" cy="8.25" r="1" fill="#2e3436" /><circle cx="6.25" cy="11.75" r="1" fill="#2e3436" /><circle cx="9.75" cy="11.75" r="1" fill="#2e3436" />"##,
    ),
    (
        "emblems",
        "emblem-ok",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><path d="M5 8.25L7.25 10.5L11 6" /></g>"##,
    ),
    (
        "emblems",
        "emblem-system",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13.065 6.702L14.719 6.933L14.719 9.067L13.065 9.298L12.5 10.669L13.505 11.998L11.998 13.505L10.669 12.5L9.298 13.065L9.067 14.719L6.933 14.719L6.702 13.065L5.331 12.5L4.002 13.505L2.495 11.998L3.5 10.669L2.935 9.298L1.281 9.067L1.281 6.933L2.935 6.702L3.5 5.331L2.495 4.002L4.002 2.495L5.331 3.5L6.702 2.935L6.933 1.281L9.067 1.281L9.298 2.935L10.669 3.5L11.998 2.495L13.505 4.002L12.5 5.331Z" /><circle cx="8" cy="8" r="2" /></g>"##,
    ),
    (
        "emblems",
        "emblem-synchronizing",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 5.75A6.385 6.385 0 0 1 13.595 4.75M14 10.25A6.385 6.385 0 0 1 2.405 11.25" /><path d="M13.595 1.5V4.75H10.25M2.405 14.5V11.25H5.75" /></g>"##,
    ),
    (
        "emotes",
        "face-smile",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><path d="M5 10.25A3.522 3.522 0 0 0 11 10.25" /></g><circle cx="5.5" cy="6" r="0.85" fill="#2e3436" /><circle cx="10.5" cy="6" r="0.85" fill="#2e3436" />"##,
    ),
    (
        "emotes",
        "emoji-people",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><path d="M5 10.25A3.522 3.522 0 0 0 11 10.25" /></g><circle cx="5.5" cy="6" r="0.85" fill="#2e3436" /><circle cx="10.5" cy="6" r="0.85" fill="#2e3436" />"##,
    ),
    (
        "emotes",
        "emoji-recent",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><path d="M8 4.25V8L10.75 10" /></g>"##,
    ),
    (
        "emotes",
        "emoji-body",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="3" r="1.5" /><path d="M2.75 7.25L8 8.25L13.25 7.25M8 8.25V11.25M8 11.25L5.75 14.75M8 11.25L10.25 14.75" /></g>"##,
    ),
    (
        "emotes",
        "emoji-nature",
        r##"<g transform="translate(0 -0.5)"><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 15.25V8" /><path d="M8 10.25C8 6.5 5.5 4.25 2.25 4.25C2.25 8 4.75 10.25 8 10.25Z" /><path d="M8 8C8 4.25 10.5 1.75 13.75 1.75C13.75 5.5 11.25 8 8 8Z" /></g></g>"##,
    ),
    (
        "emotes",
        "emoji-food",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 4.25C7 3.336 2.25 3 2.25 7.5C2.25 11.259 4.797 14.25 6.75 14C7.25 14.068 7.5 13.844 8 13.844S8.75 14.068 9.25 14C11.203 14.25 13.75 11.259 13.75 7.5C13.75 3 9 3.336 8 4.25Z" /><path d="M8 4.25C8 3.25 8.45 2.25 9.75 1.5" /></g>"##,
    ),
    (
        "emotes",
        "emoji-travel",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.25 6.85L3.4 3.45C3.7 2.65 4.25 2.35 5.15 2.35H10.85C11.75 2.35 12.3 2.65 12.6 3.45L13.75 6.85" /><path d="M2.25 6.85C1.55 7.05 1.25 7.55 1.25 8.35V10.35C1.25 11.05 1.65 11.35 2.35 11.35H13.65C14.35 11.35 14.75 11.05 14.75 10.35V8.35C14.75 7.55 14.45 7.05 13.75 6.85Z" /><path d="M2.5 11.35V12.9A0.75 0.75 0 0 0 3.25 13.65H4.25A0.75 0.75 0 0 0 5 12.9V11.35M11 11.35V12.9A0.75 0.75 0 0 0 11.75 13.65H12.75A0.75 0.75 0 0 0 13.5 12.9V11.35" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M6.75 9.1H9.25" /></g><circle cx="4" cy="9.1" r="0.85" fill="#2e3436" /><circle cx="12" cy="9.1" r="0.85" fill="#2e3436" />"##,
    ),
    (
        "emotes",
        "emoji-activities",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6.75" /><path d="M3.539 2.952C5.887 5.77 5.887 10.23 3.539 13.048M12.461 2.952C10.113 5.77 10.113 10.23 12.461 13.048" /></g>"##,
    ),
    (
        "emotes",
        "emoji-objects",
        r##"<g transform="translate(0 -0.5)"><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 15.25H10.5M5.25 12.25H10.75V10.75C12 9.472 12.75 8.1 12.75 6.25A4.862 4.862 0 0 0 3.25 6.25C3.25 8.1 4 9.472 5.25 10.75Z" /></g></g>"##,
    ),
    (
        "emotes",
        "emoji-symbols",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M8 14.25S1.25 10.23 1.25 5.5A3.522 3.522 0 0 1 8 4.25A3.522 3.522 0 0 1 14.75 5.5C14.75 10.23 8 14.25 8 14.25Z" /></g>"##,
    ),
    (
        "emotes",
        "emoji-flags",
        r##"<g transform="translate(0 -0.5)"><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.75 15V1.75M2.75 2.25H13.5L11 5.5L13.5 8.75H2.75" /></g></g>"##,
    ),
];

/// Meridian's own names, installed in hicolor too so that any theme has them.
pub const OWN: &[(&str, &str, &str)] = &[
    (
        "actions",
        "control-center",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 2.25H6C7.371 2.25 7.75 2.629 7.75 4V4.5C7.75 5.871 7.371 6.25 6 6.25H3C1.629 6.25 1.25 5.871 1.25 4.5V4C1.25 2.629 1.629 2.25 3 2.25Z" /><path d="M12.5 2.25H13C14.371 2.25 14.75 2.629 14.75 4V4.5C14.75 5.871 14.371 6.25 13 6.25H12.5C11.129 6.25 10.75 5.871 10.75 4.5V4C10.75 2.629 11.129 2.25 12.5 2.25Z" /><path d="M3 9.75H3.5C4.871 9.75 5.25 10.129 5.25 11.5V12C5.25 13.371 4.871 13.75 3.5 13.75H3C1.629 13.75 1.25 13.371 1.25 12V11.5C1.25 10.129 1.629 9.75 3 9.75Z" /><path d="M10 9.75H13C14.371 9.75 14.75 10.129 14.75 11.5V12C14.75 13.371 14.371 13.75 13 13.75H10C8.629 13.75 8.25 13.371 8.25 12V11.5C8.25 10.129 8.629 9.75 10 9.75Z" /></g>"##,
    ),
    (
        "status",
        "display-brightness-auto",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13.75 8L14.75 8" /><path d="M12.007 12.007L12.774 12.774" /><path d="M8 13.75L8 14.75" /><path d="M3.993 12.007L3.226 12.774" /><path d="M2.25 8L1.25 8" /><path d="M3.993 3.993L3.226 3.226" /><path d="M8 2.25L8 1.25" /><path d="M12.007 3.993L12.774 3.226" /></g><g fill="none" stroke="#2e3436" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><path d="M6.25 10.25L8 5.75L9.75 10.25M6.704 8.918H9.296" /></g>"##,
    ),
    (
        "status",
        "display-hdr",
        r##"<path d="M0.5 4.5H1.75V7.369H3.25V4.5H4.5V11.5H3.25V8.631H1.75V11.5H0.5Z" fill="#2e3436" /><path d="M5.75 4.5H7.75A2 2 0 0 1 9.75 6.5V9.5A2 2 0 0 1 7.75 11.5H5.75ZM7 5.75V10.25H7.75A0.75 0.75 0 0 0 8.5 9.5V6.5A0.75 0.75 0 0 0 7.75 5.75Z" fill="#2e3436" fill-rule="evenodd" /><path d="M10.75 4.5H13.75A1.998 1.998 0 0 1 14.256 8.158L15.5 11.5H13.941L12.942 8.473H12V11.5H10.75ZM12 5.582V7.264H13.467A0.841 0.841 0 0 0 13.467 5.582Z" fill="#2e3436" fill-rule="evenodd" />"##,
    ),
    (
        "actions",
        "file-transfer",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.25 4.75H13.75M11 2L13.75 4.75L11 7.5M13.75 11.25H2.25M5 8.5L2.25 11.25L5 14" /></g>"##,
    ),
    (
        "status",
        "keep-awake",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.25 6.5H11V11A3.25 3.25 0 0 1 7.75 14.25H5.5A3.25 3.25 0 0 1 2.25 11Z" /><path d="M11 7.75H12A1.75 1.75 0 0 1 12 11.25H11M5.25 1.5V3.75M8 1.5V3.75" /></g>"##,
    ),
    (
        "devices",
        "keyboard-floating",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 2.25L13 2.25C14.34 2.25 14.75 2.74 14.75 4L14.75 8.5C14.75 10.02 14.34 10.25 13 10.25L3 10.25C1.66 10.25 1.25 10.02 1.25 8.5L1.25 4C1.25 2.74 1.66 2.25 3 2.25Z" /><path d="M5.25 7.75H10.75M5.5 13.75H10.5" /></g><circle cx="4" cy="5.25" r="0.75" fill="#2e3436" /><circle cx="6.67" cy="5.25" r="0.75" fill="#2e3436" /><circle cx="9.33" cy="5.25" r="0.75" fill="#2e3436" /><circle cx="12" cy="5.25" r="0.75" fill="#2e3436" />"##,
    ),
    (
        "status",
        "network-mesh",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="3.75" r="1.75" /><circle cx="3.5" cy="12" r="1.75" /><circle cx="12.5" cy="12" r="1.75" /><path d="M7.064 5.192L4.256 10.392M8.936 5.192L11.744 10.392M5.25 12H10.75" /></g>"##,
    ),
    (
        "categories",
        "preferences-desktop-multitasking",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.773 6.75L12.227 6.75C13.897 6.75 14.25 7.195 14.25 8.866L14.25 12.736C14.25 14.406 13.897 14.75 12.227 14.75L3.773 14.75C2.103 14.75 1.75 14.406 1.75 12.736L1.75 8.866C1.75 7.195 2.103 6.75 3.773 6.75Z" /><path d="M3.5 4.25H12.5M5.5 1.75H10.5" /></g>"##,
    ),
    (
        "categories",
        "screen-time",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.762 2.25L13.238 2.25C14.426 2.25 14.75 2.654 14.75 3.842L14.75 9.998C14.75 11.186 14.426 11.75 13.238 11.75L2.762 11.75C1.574 11.75 1.25 11.186 1.25 9.998L1.25 3.842C1.25 2.654 1.574 2.25 2.762 2.25Z" /><path d="M8 11.75V13.75M5.5 13.75H10.5" /><path d="M8 5.25V7L9.75 8.25" /></g>"##,
    ),
    (
        "categories",
        "system-monitor",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4.274 1.25L11.726 1.25C14.091 1.25 14.75 1.909 14.75 4.274L14.75 11.726C14.75 14.091 14.091 14.75 11.726 14.75L4.274 14.75C1.909 14.75 1.25 14.091 1.25 11.726L1.25 4.274C1.25 1.909 1.909 1.25 4.274 1.25Z" /><path d="M4 10.5L6.75 7.75L8.75 9.5L12 6" /></g>"##,
    ),
    (
        "status",
        "torch",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.75 1.5H12.25V3.75L10.25 6V13.5A1 1 0 0 1 9.25 14.5H6.75A1 1 0 0 1 5.75 13.5V6L3.75 3.75Z" /><path d="M3.75 3.75H12.25" /></g><circle cx="8" cy="8.75" r="0.8" fill="#2e3436" />"##,
    ),
];

/// The apps' own symbolic icons, installed in hicolor beside their color ones.
pub const APPS: &[(&str, &str)] = &[
    (
        "meridian",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" opacity=".3"><path d="M8 6.75A3.375 4.59 0 0 1 14.75 6.75V14" /></g><g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M1.25 14V6.75A3.375 4.59 0 0 1 8 6.75V14" /></g>"##,
    ),
    (
        "org.hexmoss.meridian.Settings",
        r##"<g fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13.065 6.702L14.719 6.933L14.719 9.067L13.065 9.298L12.5 10.669L13.505 11.998L11.998 13.505L10.669 12.5L9.298 13.065L9.067 14.719L6.933 14.719L6.702 13.065L5.331 12.5L4.002 13.505L2.495 11.998L3.5 10.669L2.935 9.298L1.281 9.067L1.281 6.933L2.935 6.702L3.5 5.331L2.495 4.002L4.002 2.495L5.331 3.5L6.702 2.935L6.933 1.281L9.067 1.281L9.298 2.935L10.669 3.5L11.998 2.495L13.505 4.002L12.5 5.331Z" /><circle cx="8" cy="8" r="2" /></g>"##,
    ),
];

/// The app grid's squares on the 24 grid, thinner than the 16 grid's grown.
pub const APP_GRID_24: &str = r##"<path d="M1.688 1.188L3.063 1.188C3.455 1.188 3.563 1.296 3.563 1.688L3.563 3.063C3.563 3.455 3.455 3.563 3.063 3.563L1.688 3.563C1.296 3.563 1.188 3.455 1.188 3.063L1.188 1.688C1.188 1.296 1.296 1.188 1.688 1.188Z" fill="#2e3436" /><path d="M7.312 1.188L8.687 1.188C9.079 1.188 9.187 1.296 9.187 1.688L9.187 3.063C9.187 3.455 9.079 3.563 8.687 3.563L7.312 3.563C6.92 3.563 6.812 3.455 6.812 3.063L6.812 1.688C6.812 1.296 6.92 1.188 7.312 1.188Z" fill="#2e3436" /><path d="M12.938 1.188L14.313 1.188C14.705 1.188 14.813 1.296 14.813 1.688L14.813 3.063C14.813 3.455 14.705 3.563 14.313 3.563L12.938 3.563C12.546 3.563 12.438 3.455 12.438 3.063L12.438 1.688C12.438 1.296 12.546 1.188 12.938 1.188Z" fill="#2e3436" /><path d="M1.688 6.812L3.063 6.812C3.455 6.812 3.563 6.92 3.563 7.312L3.563 8.687C3.563 9.079 3.455 9.187 3.063 9.187L1.688 9.187C1.296 9.187 1.188 9.079 1.188 8.687L1.188 7.312C1.188 6.92 1.296 6.812 1.688 6.812Z" fill="#2e3436" /><path d="M7.312 6.812L8.687 6.812C9.079 6.812 9.187 6.92 9.187 7.312L9.187 8.687C9.187 9.079 9.079 9.187 8.687 9.187L7.312 9.187C6.92 9.187 6.812 9.079 6.812 8.687L6.812 7.312C6.812 6.92 6.92 6.812 7.312 6.812Z" fill="#2e3436" /><path d="M12.938 6.812L14.313 6.812C14.705 6.812 14.813 6.92 14.813 7.312L14.813 8.687C14.813 9.079 14.705 9.187 14.313 9.187L12.938 9.187C12.546 9.187 12.438 9.079 12.438 8.687L12.438 7.312C12.438 6.92 12.546 6.812 12.938 6.812Z" fill="#2e3436" /><path d="M1.688 12.438L3.063 12.438C3.455 12.438 3.563 12.546 3.563 12.938L3.563 14.313C3.563 14.705 3.455 14.813 3.063 14.813L1.688 14.813C1.296 14.813 1.188 14.705 1.188 14.313L1.188 12.938C1.188 12.546 1.296 12.438 1.688 12.438Z" fill="#2e3436" /><path d="M7.312 12.438L8.687 12.438C9.079 12.438 9.187 12.546 9.187 12.938L9.187 14.313C9.187 14.705 9.079 14.813 8.687 14.813L7.312 14.813C6.92 14.813 6.812 14.705 6.812 14.313L6.812 12.938C6.812 12.546 6.92 12.438 7.312 12.438Z" fill="#2e3436" /><path d="M12.938 12.438L14.313 12.438C14.705 12.438 14.813 12.546 14.813 12.938L14.813 14.313C14.813 14.705 14.705 14.813 14.313 14.813L12.938 14.813C12.546 14.813 12.438 14.705 12.438 14.313L12.438 12.938C12.438 12.546 12.546 12.438 12.938 12.438Z" fill="#2e3436" />"##;

/// Names drawn as another icon, linked to it: context, name and target.
pub const LINKS: &[(&str, &str, &str)] = &[
    ("status", "audio-volume-overamplified", "audio-volume-high"),
    (
        "status",
        "microphone-sensitivity-muted",
        "microphone-disabled",
    ),
    ("status", "network-offline", "network-wired-disconnected"),
    ("status", "non-starred", "../places/folder-favorites"),
    ("status", "disk", "../devices/drive-harddisk"),
    ("status", "alarm", "../emotes/emoji-recent"),
    ("status", "channel-secure", "security-high"),
    ("status", "dialog-question", "dialog-information"),
    ("status", "user-available", "../emblems/emblem-ok"),
    (
        "categories",
        "applications-games",
        "../devices/input-gaming",
    ),
    ("categories", "applications-system", "preferences-system"),
    (
        "categories",
        "applications-utilities",
        "applications-engineering",
    ),
    (
        "categories",
        "preferences-desktop-display",
        "../devices/video-display",
    ),
    (
        "categories",
        "preferences-desktop-font",
        "../mimetypes/font-x-generic",
    ),
    (
        "categories",
        "preferences-desktop-wallpaper",
        "../mimetypes/image-x-generic",
    ),
    (
        "categories",
        "preferences-system-time",
        "../emotes/emoji-recent",
    ),
    (
        "categories",
        "utilities-terminal",
        "../mimetypes/application-x-executable",
    ),
    ("categories", "web-browser", "../places/folder-remote"),
    (
        "categories",
        "internet-web-browser",
        "../places/folder-remote",
    ),
    ("actions", "application-exit", "system-log-out"),
    ("actions", "document-open", "../places/folder-open"),
    ("actions", "document-open-recent", "../emotes/emoji-recent"),
    (
        "actions",
        "document-properties",
        "../categories/preferences-system",
    ),
    ("actions", "edit-clear-all", "edit-clear"),
    ("actions", "edit-find", "system-search"),
    ("actions", "format-justify-left", "view-list"),
    ("actions", "go-bottom", "go-down"),
    ("actions", "help-about", "../status/dialog-information"),
    (
        "actions",
        "system-software-install",
        "../mimetypes/package-x-generic",
    ),
    ("actions", "view-sort-ascending", "go-up"),
    ("actions", "view-sort-descending", "go-down"),
    ("actions", "window-new", "external-link"),
    ("devices", "audio-card", "audio-speakers"),
    ("devices", "media-removable", "drive-removable-media"),
    ("devices", "audio-input-microphone", "microphone"),
    ("devices", "printer-network", "printer"),
    ("devices", "radio", "../status/network-wireless"),
    ("places", "user-bookmarks", "../actions/user-bookmarks"),
    ("places", "folder-bookmark", "../actions/user-bookmarks"),
    ("places", "folder-applications", "../actions/view-grid"),
    ("places", "folder-important", "../status/dialog-warning"),
    ("places", "folder-camera", "../devices/camera-photo"),
    ("places", "folder-cd", "../devices/media-optical"),
    ("places", "folder-code", "../mimetypes/text-x-script"),
    ("places", "folder-development", "../actions/system-run"),
    ("places", "folder-games", "../devices/input-gaming"),
    ("places", "folder-locked", "../actions/system-lock-screen"),
    ("places", "folder-mail", "../status/mail-unread"),
    ("places", "folder-network", "../status/network-wired"),
    ("places", "folder-print", "../devices/printer"),
    ("places", "folder-recent", "../emotes/emoji-recent"),
    (
        "places",
        "folder-script",
        "../mimetypes/application-x-executable",
    ),
    ("places", "folder-sound", "../status/audio-volume-high"),
    ("places", "folder-sync", "../actions/view-refresh"),
    ("places", "folder-tar", "../mimetypes/package-x-generic"),
    ("places", "folder-text", "../mimetypes/text-x-generic"),
    ("places", "folder-unlocked", "../status/changes-allow"),
    ("places", "folder-videocamera", "../devices/camera-video"),
    ("places", "folder-wifi", "../status/network-wireless"),
    ("mimetypes", "application-pdf", "x-office-document"),
    ("mimetypes", "application-x-addon", "package-x-generic"),
    ("mimetypes", "text-plain", "text-x-generic"),
    (
        "mimetypes",
        "x-office-document-template",
        "x-office-document",
    ),
    ("mimetypes", "x-office-drawing-template", "x-office-drawing"),
    (
        "mimetypes",
        "x-office-presentation-template",
        "x-office-presentation",
    ),
    (
        "mimetypes",
        "x-office-spreadsheet-template",
        "x-office-spreadsheet",
    ),
    ("mimetypes", "text-x-csrc", "text-x-script"),
    ("mimetypes", "text-x-chdr", "text-x-script"),
    ("mimetypes", "text-x-c++src", "text-x-script"),
    ("mimetypes", "text-x-c++hdr", "text-x-script"),
    ("mimetypes", "text-x-objcsrc", "text-x-script"),
    ("mimetypes", "text-x-objc++src", "text-x-script"),
    ("mimetypes", "text-rust", "text-x-script"),
    ("mimetypes", "text-x-python", "text-x-script"),
    ("mimetypes", "text-x-python3", "text-x-script"),
    ("mimetypes", "application-x-shellscript", "text-x-script"),
    ("mimetypes", "text-x-java", "text-x-script"),
    ("mimetypes", "text-x-go", "text-x-script"),
    ("mimetypes", "application-javascript", "text-x-script"),
    ("mimetypes", "application-typescript", "text-x-script"),
    ("mimetypes", "text-css", "text-x-script"),
    ("mimetypes", "text-html", "text-x-script"),
    ("mimetypes", "text-x-makefile", "text-x-script"),
    ("mimetypes", "text-x-csharp", "text-x-script"),
    ("mimetypes", "text-x-kotlin", "text-x-script"),
    ("mimetypes", "text-x-scala", "text-x-script"),
    ("mimetypes", "text-x-vala", "text-x-script"),
    ("mimetypes", "text-x-lua", "text-x-script"),
    ("mimetypes", "application-x-ruby", "text-x-script"),
    ("mimetypes", "application-x-perl", "text-x-script"),
    ("mimetypes", "application-x-php", "text-x-script"),
    ("mimetypes", "text-x-meson", "text-x-script"),
    ("mimetypes", "text-x-cmake", "text-x-script"),
    ("mimetypes", "text-x-qml", "text-x-script"),
    ("mimetypes", "application-vnd.dart", "text-x-script"),
    ("mimetypes", "text-x-haskell", "text-x-script"),
    ("mimetypes", "text-x-fortran", "text-x-script"),
];
