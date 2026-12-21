# Yol haritası

Adımlar bitiş sırasına göre değil, her biri somut bir sonuçla tanımlanmış.

- **M0 — Altyapı:** Workspace kurulur. Format kodu ortak bir crate'e taşınır, yama aracı da bu crate'i kullanır.
- **M1 — ROM okuyucu:** Header, ARM9/ARM7 ikilileri, overlay tabloları ve FNT/FAT okunur. Overlay'ler listelenir. ARM9 ikilisinin sıkıştırılmış olup olmadığı kontrol edilir: birçok DS oyununda ARM9 BLZ ile sıkıştırılmış oluyor, bu oyun için henüz doğrulanmadı.
- **M2 — Ghidra keşfi:** ARM9 ve overlay'ler doğru adreslere yüklenir. Giriş noktası, ana döngü, IRQ/VBlank işleyicisi ve metin açıcı bulunur. Tek bir yaprak fonksiyon elle çevrilir.
- **M3 — Komut çözücü:** ARM ve Thumb komutları çözülür. Ghidra ya da objdump çıktısıyla karşılaştırarak test edilir.
- **M4 — İlk dikey dilim:** Açıcı fonksiyon otomatik olarak çevrilir, CPU bağlamı ve bellek modeliyle çalıştırılır. Çıktısı Rust çözücünün çıktısıyla karşılaştırılır.
- **M5 — Kontrol akışı:** BL/BLX hedefleri, ARM/Thumb geçişleri (interworking), literal pool'lar, koşullu çalıştırma, jump table'lar, indirect call ve vtable dispatch'i. Aynı adrese yüklenen overlay'ler ayrı ayrı derlenir.
- **M6 — Runtime:** Bellek haritası, IO register'ları, kesmeler, BIOS SWI HLE, CP15/TCM, ARM7 tarafı.
- **M7 — Çıktı:** İki ekranın 2D görüntüsü, gerekirse 3D. Dokunmatik ve tuş girişi. Sonra ses (SDAT) ve kayıt.
- **M8 — Başlık ekranı:** Oyun kendi koduyla PC'de başlık ekranına gelir.

## Kaynaklar
- **GBATEK** (problemkaputt.de/gbatek.htm): *DS Memory Maps*, *DS Cartridge Header*, *DS Inter Process Communication (IPC)*, *DS Video*, *DS 3D Video*, *BIOS Functions*, *ARM CPU Reference*
- **ARM Architecture Reference Manual** (ARM DDI 0100I): ARMv5TE, ARM ve Thumb komut kodlamaları, koşul kodları, interworking
- **ARM946E-S Technical Reference Manual:** CP15, TCM, cache
- **melonDS kaynak kodu:** gerçek donanım davranışını görmek için
- **N64Recomp:** statik recomp mimarisi
- **ds-decomp (dsd):** overlay ve ROM yapısı araçları
