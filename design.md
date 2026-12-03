# DESIGN.md — Aplikasi Pembaca Komik (Desktop & Android)

> Dokumen acuan desain UI/UX untuk aplikasi pembaca komik lintas platform.
> Target: **Desktop PC (Windows/Linux/macOS)** dan **Android**.
> Prinsip utama: **rapi, fokus ke bacaan, navigasi mudah dijangkau, dan bisa disembunyikan.**

---

## 1. Prinsip Desain

| Prinsip | Penjelasan |
|---|---|
| **Konten adalah raja** | Cover dan halaman komik harus jadi fokus utama. UI minimal dan tidak mengganggu. |
| **Navigasi adaptif** | Desktop: sidebar di kiri. Mobile: bottom bar di bawah. Keduanya bisa disembunyikan. |
| **Konsisten** | Satu design token (warna, spacing, radius) dipakai di kedua platform. |
| **Cepat & ringan** | Animasi singkat (≤ 250 ms), gambar di-lazy-load, skeleton saat memuat. |
| **Nyaman di mata** | Dark mode sebagai default, tersedia AMOLED hitam pekat dan mode terang. |
| **Dapat diakses** | Kontras cukup, target sentuh ≥ 48dp, dukung keyboard penuh di desktop. |

---

## 2. Platform & Breakpoint

| Kelas | Lebar | Navigasi | Keterangan |
|---|---|---|---|
| **Compact** (HP) | < 600 dp | **Bottom bar** | Android portrait |
| **Medium** (HP landscape / tablet kecil) | 600–839 dp | **Bottom bar** atau **rail ramping** | Pengguna bisa memilih |
| **Expanded** (tablet / desktop) | ≥ 840 dp | **Sidebar kiri** | Desktop PC |
| **Large** (monitor lebar) | ≥ 1280 dp | **Sidebar kiri** + konten maksimal 1600 dp di tengah | Grid lebih banyak kolom |

---

## 3. Design Tokens

### 3.1 Warna

**Dark (default)**

| Token | Hex | Pemakaian |
|---|---|---|
| `bg` | `#0F1115` | Latar utama |
| `surface` | `#171A21` | Sidebar, bottom bar, kartu |
| `surface-2` | `#1F2430` | Hover, input, chip |
| `border` | `#2A3040` | Garis pemisah |
| `text` | `#E8EAF0` | Teks utama |
| `text-muted` | `#9AA3B5` | Teks sekunder |
| `primary` | `#7C8CFF` | Aksen utama, item aktif |
| `primary-container` | `#2A3170` | Latar item aktif |
| `success` | `#4ADE80` | Sudah dibaca, selesai |
| `warning` | `#FBBF24` | Peringatan |
| `error` | `#F87171` | Gagal / hapus |

**AMOLED:** ganti `bg` menjadi `#000000` dan `surface` menjadi `#0A0A0A`.

**Light**

| Token | Hex |
|---|---|
| `bg` | `#F6F7FA` |
| `surface` | `#FFFFFF` |
| `surface-2` | `#EEF0F5` |
| `border` | `#DDE1EA` |
| `text` | `#14171F` |
| `text-muted` | `#5B6475` |
| `primary` | `#4F5DE8` |
| `primary-container` | `#E0E3FF` |

> Mode pembaca (reader) selalu memakai latar **hitam atau abu gelap** agar halaman komik menonjol, apa pun tema aplikasinya (bisa diubah di pengaturan).

### 3.2 Tipografi

| Peran | Font | Ukuran / Berat |
|---|---|---|
| Judul layar | Inter / Roboto | 24 / 600 |
| Judul bagian | Inter / Roboto | 18 / 600 |
| Judul komik (kartu) | Inter / Roboto | 14 / 500 (maks 2 baris) |
| Body | Inter / Roboto | 14 / 400 |
| Caption / meta | Inter / Roboto | 12 / 400 |
| Label navigasi | Inter / Roboto | 12 / 500 |

### 3.3 Spacing, Radius, Elevasi

- **Skala spacing (dp):** 4, 8, 12, 16, 24, 32, 48
- **Radius:** kartu cover `10`, tombol `10`, chip `999`, dialog `16`, bottom sheet `20` (sudut atas)
- **Elevasi:** gunakan border tipis + perbedaan warna surface, hindari bayangan tebal. Hanya dialog dan menu yang memakai bayangan lembut.

### 3.4 Ikon

- Gaya **outline** (aktif = **filled**), ukuran 24 dp. Disarankan Material Symbols Rounded atau Lucide.
- Ikon navigasi utama:
  - Pustaka → `library_books`
  - Jelajah → `explore`
  - Pembaruan → `new_releases`
  - Riwayat → `history`
  - Unduhan → `download`
  - Pengaturan → `settings`

---

## 4. Sistem Navigasi (INTI DESAIN)

### 4.1 Item Navigasi

Urutan tetap di kedua platform:

1. **Pustaka** (Library)
2. **Jelajah** (Browse / Sumber)
3. **Pembaruan** (Updates)
4. **Riwayat** (History)
5. **Unduhan** (Downloads)
6. **Pengaturan** (Settings)

> Di mobile, tampilkan **5 item** pada bottom bar. Item ke-6 (Pengaturan) dipindah ke tombol "Lainnya" (⋯) atau ke ikon profil di header Pustaka. Alternatif: gabungkan Riwayat ke dalam "Lainnya".

### 4.2 Desktop — Sidebar Kiri

**Tata letak**

```
┌────────┬──────────────────────────────────────────────┐
│ ▣ Logo │  Header halaman (judul, pencarian, aksi)     │
│        ├──────────────────────────────────────────────┤
│ 📚 Pustaka │                                          │
│ 🧭 Jelajah │            AREA KONTEN                   │
│ 🔔 Update  │       (grid kartu / daftar)              │
│ 🕘 Riwayat │                                          │
│ ⬇ Unduhan  │                                          │
│        │                                              │
│ ──────                                                │
│ ⚙ Setelan │                                           │
│ « Sembunyikan                                         │
└────────┴──────────────────────────────────────────────┘
```

**Tiga status sidebar**

| Status | Lebar | Tampilan | Pemicu |
|---|---|---|---|
| **Expanded** | 240 dp | Ikon + label | Default saat lebar ≥ 1280 dp |
| **Collapsed (rail)** | 72 dp | Ikon saja + tooltip saat hover | Tombol `«`, atau otomatis di 840–1279 dp |
| **Hidden** | 0 dp | Tidak terlihat, hanya *handle* tipis (4 dp) di tepi kiri | Tombol "Sembunyikan", atau pintasan `Ctrl + B` |

**Perilaku**

- Transisi lebar/slide: **200 ms**, kurva `ease-out`.
- Status terakhir **disimpan** dan dipulihkan saat aplikasi dibuka kembali.
- Saat **Hidden**: dekatkan kursor ke tepi kiri (zona 8 dp) selama 300 ms → sidebar muncul sebagai **overlay** (tidak menggeser konten), hilang otomatis saat kursor menjauh.
- Tombol kecil `☰` muncul di header halaman saat sidebar tersembunyi untuk membukanya kembali.
- Item aktif: latar `primary-container`, ikon dan teks `primary`, indikator vertikal 3 dp di sisi kiri.
- Hover item: latar `surface-2`.
- Bagian bawah sidebar: Pengaturan dan tombol collapse/hide.
- Lebar sidebar Expanded bisa diubah via drag (min 200 dp, maks 320 dp) — opsional.

**Pintasan keyboard**

| Pintasan | Aksi |
|---|---|
| `Ctrl + B` | Tampilkan / sembunyikan sidebar |
| `Ctrl + 1…5` | Pindah ke menu 1–5 |
| `Ctrl + K` atau `/` | Fokus ke pencarian |

### 4.3 Mobile (Android) — Bottom Navigation Bar

**Tata letak**

```
┌──────────────────────────────┐
│  Header (judul, cari, aksi)  │
├──────────────────────────────┤
│                              │
│        AREA KONTEN           │
│                              │
├──────────────────────────────┤
│ 📚    🧭    🔔    ⬇    ⋯    │  ← Bottom bar (64 dp)
│Pustaka Jelajah Update Unduh Lainnya│
└──────────────────────────────┘
```

**Spesifikasi**

- Tinggi **64 dp** + *safe area* (gesture bar) di bawah.
- Latar `surface`, garis atas 1 dp `border`.
- Item aktif: ikon *filled* + *pill indicator* `primary-container` di belakang ikon (64×32 dp), label berwarna `primary`.
- Item tidak aktif: ikon outline `text-muted`.
- Badge angka kecil pada **Pembaruan** (jumlah chapter baru) dan **Unduhan** (antrean).

**Cara menyembunyikan (3 cara)**

1. **Otomatis saat scroll ke bawah** → bar meluncur turun keluar layar; **scroll ke atas** → bar muncul lagi. (Bisa dimatikan di pengaturan.)
2. **Manual lewat handle:** *swipe ke bawah* pada bottom bar untuk menyembunyikan; *swipe ke atas* dari tepi bawah (handle kecil 32×4 dp) untuk memunculkan.
3. **Pengaturan → Tampilan → "Sembunyikan bar navigasi"**: pilihan `Selalu tampil` / `Sembunyikan saat scroll` / `Selalu sembunyi` (akses lewat gestur).

**Catatan**

- Di **Reader**, bottom bar **selalu disembunyikan**; yang muncul hanya kontrol reader (lihat bagian 6).
- Animasi: translateY **180 ms**, `ease-in-out`. Konten otomatis memperluas area saat bar tersembunyi.

### 4.4 Tablet / Layar Menengah

- Gunakan **navigation rail** (72 dp) di kiri, sama seperti status *Collapsed* desktop.
- Tetap bisa disembunyikan dengan cara yang sama.

---

## 5. Layar Utama

### 5.1 Pustaka (Library)

- **Header:** judul "Pustaka", kolom pencarian, tombol filter, tombol ganti tampilan (grid/list), tombol sortir.
- **Tab kategori** (chip horizontal): Semua · Sedang Dibaca · Ingin Dibaca · Selesai · + kategori buatan sendiri.
- **Grid kartu cover:**
  - Rasio cover **2:3**.
  - Kolom: Mobile 2 (compact) / 3 (landscape) · Desktop 5–8 (menyesuaikan lebar, ukuran kartu min 150 dp, maks 220 dp).
  - Overlay bawah dengan gradasi gelap: judul (maks 2 baris).
  - Badge pojok kiri atas: jumlah chapter belum dibaca (warna `primary`).
  - Badge pojok kanan atas (opsional): sumber / bendera bahasa.
  - Progress bar tipis 3 dp di dasar kartu bila sedang dibaca.
- **Aksi:** tekan lama (mobile) / klik kanan (desktop) → menu konteks: Lanjutkan baca, Tandai dibaca, Unduh, Pindah kategori, Hapus dari pustaka.
- **Mode pilih banyak:** tekan lama untuk memulai; bar aksi muncul di atas.

### 5.2 Jelajah (Browse)

- Daftar **sumber** (Sources) dengan ikon, nama, bahasa, tombol "Terbaru" dan "Populer".
- Kolom pencarian global lintas sumber.
- Hasil berupa grid kartu yang sama dengan Pustaka; komik yang sudah ada di pustaka diberi tanda centang.
- Filter via **bottom sheet** (mobile) / **panel samping kanan** (desktop): genre, status, urutan.

### 5.3 Pembaruan (Updates)

- Daftar chapter terbaru dari komik di pustaka, dikelompokkan per tanggal ("Hari ini", "Kemarin", dst.).
- Setiap baris: thumbnail cover 48×72, judul komik, nomor chapter, waktu, tombol unduh, titik status belum dibaca.
- Tombol "Refresh" dan "Tandai semua dibaca".

### 5.4 Riwayat (History)

- Daftar komik terakhir dibaca, urut waktu, tombol "Lanjutkan".
- Pencarian dan hapus riwayat (per item / semua).

### 5.5 Unduhan (Downloads)

- Antrean dengan progress bar, tombol jeda/lanjut/batal.
- Bagian "Selesai" dengan ukuran penyimpanan per komik.
- Ringkasan penyimpanan di atas (terpakai / tersedia).

### 5.6 Detail Komik

**Mobile:** header besar (cover blur sebagai latar + cover utama + judul + penulis + status), tombol utama **"Lanjutkan Baca"**, tombol sekunder (Tambah ke Pustaka, Unduh, Bagikan), sinopsis (bisa di-expand), chip genre, lalu daftar chapter.

**Desktop:** dua kolom — kiri (cover, tombol, info, sinopsis) lebar 320–360 dp; kanan (daftar chapter dengan pencarian dan sortir).

**Baris chapter:** nomor + judul, tanggal, ikon status (belum baca / sudah baca = redup / terunduh = ikon centang hijau), geser kiri/kanan (mobile) untuk tandai baca / unduh.

### 5.7 Pengaturan

Dibagi dalam grup: **Tampilan** (tema, warna aksen, mode sidebar/bottom bar), **Pembaca**, **Pustaka**, **Unduhan**, **Sumber**, **Cadangan & Pulihkan**, **Tentang**.

---

## 6. Reader (Pembaca)

Reader adalah mode **layar penuh** tanpa sidebar dan tanpa bottom bar.

### 6.1 Mode Baca

| Mode | Deskripsi |
|---|---|
| **Halaman (Paged) — Kiri ke Kanan** | Untuk komik barat |
| **Halaman (Paged) — Kanan ke Kiri** | Untuk manga |
| **Halaman — Vertikal** | Satu halaman per layar, geser atas/bawah |
| **Webtoon / Scroll Panjang** | Halaman menyambung tanpa jeda, cocok manhwa |
| **Dua halaman (spread)** | Desktop / tablet landscape |

### 6.2 Kontrol yang Muncul (toggle dengan ketuk tengah / klik tengah / tombol `M`)

```
┌──────────────────────────────────────────┐
│ ← Judul Komik · Chapter 12     ⚙  ⋯      │  ← Top bar (56 dp)
│                                          │
│                                          │
│              HALAMAN KOMIK               │
│                                          │
│                                          │
│ ⏮  ───────●────────────────  ⏭   12/34   │  ← Bottom bar: slider halaman
└──────────────────────────────────────────┘
```

- Top bar & bottom bar memakai latar `#000` opasitas 85% + blur, hilang otomatis setelah 3 dtk.
- Slider halaman mengikuti arah baca (terbalik pada mode kanan-ke-kiri).
- Indikator "Halaman X / Y" kecil selalu terlihat di sudut bawah (bisa dimatikan).

### 6.3 Gestur & Kontrol

**Mobile**

| Aksi | Hasil |
|---|---|
| Ketuk sisi kiri / kanan | Halaman sebelumnya / berikutnya (mengikuti arah baca) |
| Ketuk tengah | Tampil/sembunyikan kontrol |
| Cubit (pinch) / ketuk dua kali | Zoom |
| Geser saat zoom | Pan halaman |
| Tekan lama pada halaman | Menu: simpan gambar, bagikan, set sebagai latar |
| Tombol volume (opsional) | Pindah halaman |

**Desktop**

| Pintasan | Aksi |
|---|---|
| `←` / `→` (atau `A` / `D`) | Halaman sebelumnya / berikutnya (disesuaikan arah baca) |
| `Space` / `Shift+Space` | Scroll / halaman berikutnya / sebelumnya |
| `↑` / `↓` | Scroll (webtoon) |
| `+` / `-` / `0` | Zoom in / out / reset |
| `F` atau `F11` | Layar penuh |
| `M` | Tampil/sembunyikan kontrol |
| `[` / `]` | Chapter sebelumnya / berikutnya |
| `Esc` | Keluar reader |
| Roda mouse | Scroll / zoom (dengan `Ctrl`) |

### 6.4 Pengaturan Reader (bottom sheet / panel)

- Mode baca, arah baca
- Skala gambar: Muat layar · Muat lebar · Muat tinggi · Ukuran asli
- Latar: hitam / abu / putih
- Kecerahan & filter hangat (night light)
- Pangkas margin otomatis
- Jaga layar tetap menyala
- Tampilkan nomor halaman
- Preload halaman (default 3)

### 6.5 Akhir Chapter

Layar transisi: "Chapter 12 selesai" + tombol besar **"Lanjut ke Chapter 13"** + opsi kembali ke detail. Pada webtoon, tampilkan pemisah tipis dan muat chapter berikutnya otomatis.

---

## 7. Komponen UI

| Komponen | Spesifikasi |
|---|---|
| **Tombol utama** | Tinggi 44 dp (mobile) / 40 dp (desktop), radius 10, latar `primary`, teks putih |
| **Tombol sekunder** | Outline 1 dp `border`, teks `text` |
| **Tombol ikon** | Area 40×40 dp (desktop), 48×48 dp (mobile) |
| **Search bar** | Tinggi 44 dp, radius 999, latar `surface-2`, ikon cari di kiri, tombol hapus di kanan |
| **Chip** | Tinggi 32 dp, radius 999; aktif = `primary-container` |
| **Kartu komik** | Lihat bagian 5.1 |
| **Dialog** | Lebar maks 420 dp, radius 16, scrim hitam 50% |
| **Bottom sheet** | Radius atas 20, handle 32×4 dp di tengah atas |
| **Snackbar / toast** | Muncul di atas bottom bar (mobile) / pojok kanan bawah (desktop), 3 dtk |
| **Tooltip** | Muncul setelah hover 500 ms, hanya di desktop |
| **Skeleton** | Blok abu bergerak (shimmer) menggantikan kartu saat memuat |

---

## 8. State & Umpan Balik

- **Loading:** skeleton shimmer untuk grid & daftar; spinner kecil untuk aksi.
- **Kosong:** ilustrasi sederhana + teks + tombol aksi (mis. "Pustaka masih kosong — Jelajahi sumber").
- **Error:** pesan singkat + tombol "Coba lagi"; tampilkan penyebab bila memungkinkan (offline, sumber down).
- **Offline:** banner tipis di bawah header "Tidak ada koneksi — hanya komik terunduh yang tersedia".
- **Sukses:** snackbar singkat dengan opsi "Urungkan" untuk aksi destruktif.

---

## 9. Animasi & Gerak

| Elemen | Durasi | Kurva |
|---|---|---|
| Sidebar expand/collapse/hide | 200 ms | ease-out |
| Bottom bar hide/show | 180 ms | ease-in-out |
| Pindah layar | 220 ms | fade + slide 16 dp |
| Kontrol reader muncul/hilang | 150 ms | fade |
| Bottom sheet | 250 ms | ease-out |
| Hover kartu (desktop) | 120 ms | scale 1.02 |

Hormati pengaturan sistem **"Kurangi animasi"** → ganti dengan fade sederhana atau tanpa animasi.

---

## 10. Aksesibilitas

- Kontras teks minimal **4.5:1**.
- Target sentuh minimal **48×48 dp** (mobile).
- Semua ikon punya `contentDescription` / `aria-label`.
- Navigasi keyboard penuh di desktop dengan fokus ring 2 dp `primary` yang jelas.
- Dukung ukuran font sistem hingga 200%.
- Jangan hanya mengandalkan warna untuk status (tambahkan ikon/teks).

---

## 11. Struktur Folder Desain (disarankan)

```
/design
 ├─ tokens/
 │   ├─ colors.json
 │   ├─ typography.json
 │   └─ spacing.json
 ├─ components/
 │   ├─ SidebarNav
 │   ├─ BottomNav
 │   ├─ ComicCard
 │   ├─ ChapterTile
 │   └─ ReaderControls
 └─ screens/
     ├─ Library
     ├─ Browse
     ├─ Updates
     ├─ History
     ├─ Downloads
     ├─ Detail
     ├─ Reader
     └─ Settings
```

---

## 12. Rekomendasi Teknologi (opsional)

| Kebutuhan | Opsi |
|---|---|
| Satu basis kode Android + Desktop | **Flutter** atau **Compose Multiplatform** |
| Android saja (native) | Kotlin + Jetpack Compose + Material 3 |
| Desktop berbasis web | Tauri / Electron + React |
| State & penyimpanan | Riverpod / ViewModel, Room / SQLite |
| Pemuatan gambar | Coil (Compose) / cached_network_image (Flutter) |

---

## 13. Checklist Implementasi

- [ ] Token warna, tipografi, spacing terdefinisi dan dipakai konsisten
- [ ] Layout adaptif berdasarkan lebar jendela (Compact / Medium / Expanded)
- [ ] Sidebar desktop: Expanded, Collapsed, Hidden + `Ctrl+B` + hover-reveal
- [ ] Bottom bar mobile: hide saat scroll + swipe + opsi di pengaturan
- [ ] Status navigasi tersimpan antar sesi
- [ ] Reader: mode paged (LTR/RTL), vertikal, webtoon
- [ ] Pintasan keyboard desktop
- [ ] Skeleton, empty state, error state, offline state
- [ ] Tema Dark, AMOLED, Light
- [ ] Uji aksesibilitas dan ukuran font besar
