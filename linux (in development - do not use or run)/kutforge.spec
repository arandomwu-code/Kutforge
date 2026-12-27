Name:           kutforge
Version:        %{kf_version}
Release:        1
Summary:        Edit videos on your own computer
License:        PolyForm-Noncommercial-1.0.0
URL:            https://sites.google.com/view/kutforge/home
BuildArch:      x86_64
# What the program looks for only once it runs. Named by file, because every distribution calls the packages differently.
Requires:       libX11.so.6()(64bit)
Requires:       libX11-xcb.so.1()(64bit)
Requires:       libXcursor.so.1()(64bit)
Requires:       libXi.so.6()(64bit)
Requires:       libxkbcommon.so.0()(64bit)
Requires:       libxkbcommon-x11.so.0()(64bit)
Requires:       libwayland-client.so.0()(64bit)
Requires:       libvulkan.so.1()(64bit)
Requires:       libEGL.so.1()(64bit)
Recommends:     libva.so.2()(64bit)
Recommends:     libva-drm.so.2()(64bit)
Recommends:     mesa-vulkan-drivers
Recommends:     mesa-dri-drivers
Recommends:     xdg-desktop-portal
Recommends:     xdg-utils
Recommends:     zenity
Recommends:     pipewire-alsa
%global __strip /bin/true
%global debug_package %{nil}
%global _build_id_links none
%global __brp_mangle_shebangs %{nil}
# Its own copies of the codecs are nobody else's.
%global __provides_exclude_from ^/usr/lib/kutforge/.*$
%global __requires_exclude ^lib(avcodec|avformat|avutil|swresample|swscale)\\.so.*$

%description
A video editor that works offline: several tracks, keyframes, transitions,
titles, masks, sound tools and export. Free for noncommercial use.

%install
cp -a %{kf_tree}/. %{buildroot}/

%files
%attr(0755,root,root) %dir /usr/lib/kutforge
/usr/lib/kutforge/*
/usr/bin/kutforge
/usr/share/applications/com.kutforge.editor.desktop
/usr/share/icons/hicolor/*/apps/com.kutforge.editor.png
/usr/share/metainfo/com.kutforge.editor.metainfo.xml
/usr/share/mime/packages/com.kutforge.editor.xml

%post
for c in "update-desktop-database -q /usr/share/applications" "update-mime-database /usr/share/mime" "gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor"; do command -v ${c%% *} >/dev/null 2>&1 && $c >/dev/null 2>&1; done; :
%postun
for c in "update-desktop-database -q /usr/share/applications" "update-mime-database /usr/share/mime" "gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor"; do command -v ${c%% *} >/dev/null 2>&1 && $c >/dev/null 2>&1; done; :
