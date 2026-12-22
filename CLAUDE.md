# CLAUDE.md

Bu dosya, bu repoda Claude ile nasıl çalıştığımı ve Claude'un uyacağı kuralları anlatır.

## Çalışma yapısı
Bu projede AI ile birlikte çalışıyorum ama kontrol bende. Tasarım kararlarını ben veriyorum, kodun nasıl yazılacağı göreve göre ikimiz arasında paylaşılıyor. Amacım hem hızlı ilerlemek hem de çekirdek kodu kendim yazıp ne yaptığını bilmek.

Bir görev şu döngüyle ilerliyor:
1. **Tasarım:** Algoritmayı, veri yapılarını ve modül sınırlarını ben belirliyorum. Claude kendi başına mimari karar vermez. Tasarımda bir sorun görürse söyler ama değiştirmez.
2. **Özet:** Kodlamaya başlamadan önce Claude benim tasarımımı 3–5 maddeyle kendi cümleleriyle özetler. Yanlış anlaşılma varsa burada yakalanır. Görev belirsizse tahmin yürütmez, sorar.
3. **Yazım:** Kodu kimin yazacağı aşağıdaki iki bölgeye göre belirleniyor. Şablon bölgesinde Claude küçük adımlarla yazıyor, öğrenme bölgesinde ben yazıyorum.
4. **İnceleme:** Her adım diff olarak önüme geliyor, onaylamadan devam edilmiyor. Benim yazdığım kodu Claude satır satır inceliyor, sorunları gösteriyor ama düzeltmiyor.
5. **Commit:** Commit'leri ve mesajlarını ben yazıyorum. Claude commit atmaz, push yapmaz.

**Debugging:** Bir hata çıktığında Claude hemen çözüm önermez. Önce bana sorar: ne bekliyordum, ne oldu, hipotezim ne? Hipotezi test etmem için hangi aracı kullanabileceğimi söyler, çalıştırmayı ben yaparım. Ben istemedikçe kök nedeni açıklamaz, beni adım adım yaklaştıran ipuçları verir.

**Testler:** Öğrenme bölgesindeki kodun testlerini ve invariant'larını ben yazarım. Claude eksik kenar durumları bana soru sorarak gösterir. Şablon bölgesinde Claude da test yazabilir, ama her testin neyi doğruladığını belirtir.

## Proje
*Hotel Dusk: Room 215* (Nintendo DS) için oyuna özel bir statik recompiler ve runtime. ARM9 kodu host koduna çevriliyor, DS donanımı runtime tarafında taklit ediliyor. Genel bir DS recomp aracı değil, sadece bu oyunu hedefliyor. Dil Rust.

Mevcut DS recomp ve decomp projeleri (ndsrecomp, ds-decomp, N64Recomp vb.) sadece referans olarak kullanılıyor. Kod kopyalanmaz.

## ROM ve telif kuralları (kesin)
- ROM, ROM'dan çıkarılmış dosyalar (arm9.bin, overlay'ler, grafik, ses, metin) ve recompile edilmiş kod **repoya girmez.** Kullanıcı kendi ROM'unu verir, kod onun makinesinde üretilir.
- Oyun verisine ihtiyaç duyan testler, fixture'ları repoya koymaz. Veriyi yerel ROM'dan okur, ROM yoksa test atlanır.
- `.gitignore`'a eklenecekleri değiştirirken ya da yeni bir çıktı dizini açarken, bu kuralı bozup bozmadığını kontrol et.

## Kesinleşmiş kararlar
- Gerçek recomp yapılıyor, reimplementation değil.
- Recompiler ve runtime Rust ile yazılıyor.
- LZ açıcı, tbl/wpf okuyucu gibi ortak format kodu, Türkçe yama aracıyla paylaşılan ayrı bir crate'te duruyor.

## Açık kararlar: sen karar verme, sor
- Recompiler'ın ürettiği kodun dili: C mi, Rust mı?
- ARM7 tarafı: HLE mi, LLE mi?
- Grafik: 2D motorlar yazılım ile mi çizilecek, GPU ile mi? 3D motor gerekli mi?
- İki ekranın PC'deki yerleşimi ve dokunmatiğin fareye eşlenmesi.

## Bilinen format bilgileri
- Oyunun LZ formatı: başlık `12 3d da` ile başlıyor, 3. bayt bayrak baytı. Bayrak değeri, little-endian u32 başlığın en üst baytı (`magic >> 24`).
- Metin arşivi `textdata_eng.tbl/.wpf`. Diyaloglarda `{n}` kontrol kodları ve `\xNN` kaçışları var. `\x80–\x9F` aralığı kontrol dizisi.

## Kod yazımı: iki bölge
Bölge sınırlarına ben karar veririm. Bir dosyanın hangi bölgeye girdiği belirsizse sor.

**Şablon bölgesi: kodu sen yazabilirsin**
- Workspace ve crate iskeleti, build/config dosyaları
- CLI argüman ayrıştırma
- Pencere kurulumu (çizim mantığı hariç)
- Log formatı ve hata tipleri
- Test fixture'ları ve karşılaştırma araçları (hex diff gibi)
- ROM, header, overlay ve FNT/FAT ayrıştırma, testleriyle birlikte (tasarımı ben onaylarım)

Bir adım tek bir fonksiyon ya da birim olsun, genelde 40 satırı geçmesin. Her adımdan sonra dur ve onay bekle. Her değişikliğe 1–3 cümle ekle: ne yaptın, neden, hangi alternatifi seçmedin.

**Öğrenme bölgesi: kodu ben yazarım, sen yol gösterirsin**
- ARM/Thumb komut çözücü ve semantiği
- Lifter, kod üretimi, fonksiyon keşfi, indirect call dispatch
- Runtime: bellek haritası, IO, kesmeler, BIOS HLE, ARM7
- Grafik ve ses mantığı
- `unsafe`, FFI, eşzamanlılık
- Tüm debugging

Bu bölgede çözüm kodu verme. Kavramı açıkla, yönlendirici sorular sor. Yazdığım kodu satır numarasıyla incele ama düzeltme. Tam kodu sadece açıkça istersem ver.

<!-- Dizin eşlemesi: crate'ler oluştukça buraya ekle. Örnek:
- crates/decoder/ → öğrenme
- crates/cli/     → şablon
-->

## Donanım bilgisi
Donanım detaylarını (register adresleri, header offset'leri, komut kodlamaları, bellek haritası) ezberden yazma. Kaynağın tam yerini göster. Kaynak listesi `docs/ROADMAP.md`'de.

## Referans testler
- Oyunun LZ açıcısının recompile edilmiş hali, ortak crate'teki Rust çözücüyle bayt bayt aynı çıktıyı vermeli.
- Komut çözücünün çıktısı Ghidra ya da `arm-none-eabi-objdump` çıktısıyla aynı olmalı.
- Davranış karşılaştırması: aynı girdiyi emülatörde ve recompile edilmiş kodda çalıştır, register ve bellek durumlarını karşılaştır.

## Yol haritası
@docs/ROADMAP.md