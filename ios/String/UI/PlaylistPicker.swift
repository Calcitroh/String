import SwiftUI

/// A heart that likes or unlikes the song; String on the PC gets the change at the next sync. In the mockups there is
/// no String, and it does nothing.
struct HeartButton: View {
    let song: String
    let liked: Bool
    var size: CGFloat = 16
    /// The square a finger can hit, the heart in its middle.
    var box: CGFloat = 32
    var on: RGBA = Palette.secondary
    var off: RGBA = Palette.faint
    @Environment(LibraryStore.self) private var hub: LibraryStore?

    var body: some View {
        Button {
            if liked {
                hub?.unlike(song)
            } else {
                hub?.like(song)
            }
        } label: {
            Image(systemName: liked ? "heart.fill" : "heart")
                .font(.system(size: size))
                .foregroundStyle((liked ? on : off).color)
                .frame(width: box, height: box)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(liked ? "Unlike" : "Like")
    }
}

/// Add to playlist, over Now Playing: a new playlist by name first, then String's playlists newest first. A playlist
/// that already holds the song says so and isn't offered.
struct PlaylistPicker: View {
    let library: Library
    let song: Song
    var close: () -> Void = {}
    @Environment(LibraryStore.self) private var hub: LibraryStore?
    @State private var asking = false
    @State private var name = ""

    var body: some View {
        ZStack(alignment: .bottom) {
            Color.black.opacity(0.62)
                .ignoresSafeArea()
                .onTapGesture(perform: close)
            VStack(alignment: .leading, spacing: 0) {
                HStack(alignment: .center) {
                    VStack(alignment: .leading, spacing: 4) {
                        HeadingText("Add to playlist", size: 12)
                        Text(song.title)
                            .font(Typeface.ui(13))
                            .foregroundStyle(Palette.muted.color)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 8)
                    GlyphButton(symbol: "xmark", size: 14, color: Palette.muted, label: "Close", action: close)
                }
                .padding(.bottom, 12)
                Rule(color: Palette.hair)
                ScrollView {
                    VStack(spacing: 0) {
                        Button {
                            asking = true
                        } label: {
                            // Not "New playlist": that is what String names a playlist it makes, so one by
                            // that name may well be in the list below.
                            PickRow(title: "Make a playlist", note: nil) {
                                Image(systemName: "plus")
                                    .font(.system(size: 15, weight: .medium))
                                    .foregroundStyle(Palette.secondary.color)
                                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                                    .background(Palette.raised.color)
                            }
                        }
                        .buttonStyle(.plain)
                        ForEach(library.playlists.reversed()) { playlist in
                            let holds = playlist.songs.contains(song.id)
                            Button {
                                hub?.add(song.id, to: playlist.id)
                                close()
                            } label: {
                                PickRow(
                                    title: playlist.name, note: holds ? "ADDED" : songCount(playlist.songs.count),
                                    dim: holds
                                ) {
                                    PlaylistCover(playlist: playlist, library: library)
                                }
                            }
                            .buttonStyle(.plain)
                            .disabled(holds)
                            .accessibilityHint(holds ? Text("This song is already in it.") : Text(""))
                        }
                    }
                }
                .scrollIndicators(.hidden)
                .frame(maxHeight: 380)
            }
            .padding(.horizontal, 18)
            .padding(.top, 16)
            .padding(.bottom, 8)
            .background(Palette.deep.color)
            .overlay(alignment: .top) { Rule(color: Palette.hair2) }
            if asking {
                NamePrompt(
                    name: $name,
                    make: {
                        if let made = hub?.newPlaylist(named: name) {
                            hub?.add(song.id, to: made)
                        }
                        close()
                    },
                    cancel: { asking = false })
            }
        }
    }
}

/// One row of the picker: a small picture, the name, and a note in mono on the right.
private struct PickRow<Picture: View>: View {
    let title: String
    let note: String?
    var dim = false
    @ViewBuilder var picture: () -> Picture

    var body: some View {
        HStack(spacing: 12) {
            picture()
                .frame(width: 42, height: 42)
                .clipped()
            Text(title)
                .font(Typeface.ui(15, .medium))
                .foregroundStyle((dim ? Palette.faint : Palette.text).color)
                .lineLimit(1)
            Spacer(minLength: 8)
            if let note {
                Text(note)
                    .font(Typeface.mono(11))
                    .foregroundStyle(Palette.faint.color)
            }
        }
        .padding(.vertical, 7)
        .contentShape(Rectangle())
    }
}

/// Asks for a new playlist's name, in a panel over the screen. An empty name makes "New playlist", as String does.
struct NamePrompt: View {
    @Binding var name: String
    var make: () -> Void
    var cancel: () -> Void
    @FocusState private var typing: Bool

    var body: some View {
        ZStack {
            Color.black.opacity(0.62)
                .ignoresSafeArea()
                .onTapGesture(perform: cancel)
            VStack(alignment: .leading, spacing: 16) {
                HeadingText("Make a playlist", size: 12)
                VStack(alignment: .leading, spacing: 6) {
                    HeadingText("Name", size: 10, color: Palette.faint)
                    TextField("", text: $name, prompt: Text("New playlist").foregroundStyle(Palette.faint.color))
                        .font(Typeface.ui(15))
                        .foregroundStyle(Palette.text.color)
                        .textInputAutocapitalization(.sentences)
                        // The plain return key: iOS draws Done in bright blue. The cursor is white for the same reason.
                        .submitLabel(.return)
                        .tint(Palette.text.color)
                        .focused($typing)
                        .onSubmit(make)
                        .padding(.horizontal, 12)
                        .frame(height: 42)
                        .background(Palette.bg2.color)
                        .overlay(Rectangle().strokeBorder(Palette.hair2.color, lineWidth: 1))
                }
                HStack(spacing: 10) {
                    Spacer()
                    OutlineButton(title: "Cancel", action: cancel)
                    OutlineButton(title: "Make it", strong: true, action: make)
                }
            }
            .padding(20)
            .background(Palette.panel.color)
            .overlay(Rectangle().strokeBorder(Palette.hair2.color, lineWidth: 1))
            .padding(.horizontal, 26)
        }
        .onAppear { typing = true }
    }
}
