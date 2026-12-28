//! The everyday kinds of source, in each style, as Word for Mac 16.114 writes them. They're a part of the test data of
//! docx (https://github.com/dolanmiu/docx, MIT License, Copyright (c) 2016 Dolan), which has Word's output for
//! many more. `<i>`, `<b>` and `<u>` stand for formatting, and `<br>` for a line break.

/// A source's tag, its citation, and its entry.
type Line = (&'static str, &'static str, &'static str);

/// For each style, what a citation of a source says, and its entry in the bibliography.
pub const WORD: [(&str, [Line; 10]); 7] = [
    (
        "APA",
        [
            (r#"BkA1"#, r#"(Baker, 2010)"#, r#"Baker, A. (2010). <i>The Art of Pizza.</i> Naples: Forno Press."#),
            (
                r#"BkA3"#,
                r#"(Smith, Jones, & Patel, Three Cheeses, 2012)"#,
                r#"Smith, J., Jones, M. A., & Patel, R. (2012). <i>Three Cheeses.</i> London: Crust Books."#,
            ),
            (
                r#"BkCorp"#,
                r#"(World Pizza Association, 2016)"#,
                r#"World Pizza Association. (2016). <i>Pizza Standards.</i> Rome: WPA Press."#,
            ),
            (r#"BkNone"#, r#"(Anonymous Pies, 2018)"#, r#"<i>Anonymous Pies.</i> (2018). Paris: Four."#),
            (
                r#"BkSec"#,
                r#"(Fisher, 2008)"#,
                r#"Fisher, P. (2008). Tomatoes. In E. Clark, & G. Hall (Ed.), <i>The Garden Kitchen</i> (O. Reed, Trans., 3rd ed., Vol. 2, pp. 101-120). Boston, Massachusetts, United States: Harbor House."#,
            ),
            (
                r#"Jour1"#,
                r#"(Lee & Kim, 2018)"#,
                r#"Lee, D., & Kim, S. (2018, March 14). Crust Hydration and Bake Time. (L. Ward, Ed.) <i>Journal of Baking Science, 12</i>(4), 233-250."#,
            ),
            (
                r#"Per1"#,
                r#"(Young, 2020)"#,
                r#"Young, S. (2020, June 5). The Slice Economy. (A. King, Ed.) <i>Pizza Weekly, 44</i>(23), pp. 10-12."#,
            ),
            (
                r#"Conf1"#,
                r#"(Scott, 2017)"#,
                r#"Scott, I. (2017). Ovens at Scale. In N. Bell (Ed.), <i>International Pizza Conference.</i> <i>1</i>, pp. 77-84. Milan: IPC."#,
            ),
            (
                r#"Rep1"#,
                r#"(Adams, 2016)"#,
                r#"Adams, Z. (2016). <i>Flour Supply in 2016.</i> Grain Institute, Department of Milling. Kansas City: GI Press."#,
            ),
            (
                r#"Web1"#,
                r#"(Hughes, 2021)"#,
                r#"Hughes, L. (2021, January 9). <i>Stretching Dough by Hand</i>, 2. (M. Price, Editor, I. Ford, Producer, & School Media) Retrieved February 3, 2022, from Pizza School: https://example.com/stretching"#,
            ),
        ],
    ),
    (
        "Chicago",
        [
            (r#"BkA1"#, r#"(Baker 2010)"#, r#"Baker, Anna. 2010. <i>The Art of Pizza.</i> Naples: Forno Press."#),
            (
                r#"BkA3"#,
                r#"(Smith, Jones and Patel, Three Cheeses 2012)"#,
                r#"Smith, John, Mary Ann Jones, and Ravi Patel. 2012. <i>Three Cheeses.</i> London: Crust Books."#,
            ),
            (
                r#"BkCorp"#,
                r#"(World Pizza Association 2016)"#,
                r#"World Pizza Association. 2016. <i>Pizza Standards.</i> Rome: WPA Press."#,
            ),
            (r#"BkNone"#, r#"(Anonymous Pies 2018)"#, r#"2018. <i>Anonymous Pies.</i> Paris: Four."#),
            (
                r#"BkSec"#,
                r#"(Fisher 2008)"#,
                r#"Fisher, Paul. 2008. <i>Tomatoes.</i> Vol. 2, in <i>The Garden Kitchen</i>, by Emma Clark, edited by Grace Hall, translated by Owen Reed, 101-120. Boston, Massachusetts: Harbor House."#,
            ),
            (
                r#"Jour1"#,
                r#"(Lee and Kim 2018)"#,
                r#"Lee, Daniel, and Sora Kim. 2018. “Crust Hydration and Bake Time.” Edited by Lily Ward. <i>Journal of Baking Science</i> (Baking Society) 12 (4): 233-250."#,
            ),
            (r#"Per1"#, r#"(Young 2020)"#, r#"Young, Sam. 2020. “The Slice Economy.” <i>Pizza Weekly</i>, 5 June, Late ed.: 10-12."#),
            (
                r#"Conf1"#,
                r#"(Scott 2017)"#,
                r#"Scott, Ian. 2017. “Ovens at Scale.” Edited by Nora Bell. <i>International Pizza Conference.</i> Milan: IPC. 77-84."#,
            ),
            (
                r#"Rep1"#,
                r#"(Adams 2016)"#,
                r#"Adams, Zoe. 2016. <i>Flour Supply in 2016.</i> Technical report, Department of Milling, Grain Institute, Kansas City: GI Press, 1-40."#,
            ),
            (
                r#"Web1"#,
                r#"(Hughes 2021)"#,
                r#"Hughes, Leo. 2021. <i>Stretching Dough by Hand.</i> Edited by Max Price. Vers. 2. Iris Ford. 9 January. Accessed February 3, 2022. https://example.com/stretching."#,
            ),
        ],
    ),
    (
        "Harvard - Anglia",
        [
            (r#"BkA1"#, r#"(Baker, 2010)"#, r#"Baker, A., 2010. <i>The Art of Pizza. </i>Naples: Forno Press."#),
            (
                r#"BkA3"#,
                r#"(Smith, et al., 2012)"#,
                r#"Smith, J., Jones, M. A. & Patel, R., 2012. <i>Three Cheeses. </i>London: Crust Books."#,
            ),
            (
                r#"BkCorp"#,
                r#"(World Pizza Association, 2016)"#,
                r#"World Pizza Association, 2016. <i>Pizza Standards. </i>Rome: WPA Press."#,
            ),
            (r#"BkNone"#, r#"(Anon., 2018)"#, r#"Anon., 2018. <i>Anonymous Pies. </i>Paris: Four."#),
            (
                r#"BkSec"#,
                r#"(Fisher, 2008)"#,
                r#"Fisher, P., 2008. Tomatoes. In: G. Hall, ed. <i>The Garden Kitchen. </i>3rd ed. Boston(Massachusetts): Harbor House, pp. 101-120."#,
            ),
            (
                r#"Jour1"#,
                r#"(Lee & Kim, 2018)"#,
                r#"Lee, D. & Kim, S., 2018. Crust Hydration and Bake Time. <i>Journal of Baking Science, </i>14 March, 12(4), pp. 233-250."#,
            ),
            (r#"Per1"#, r#"(Young, 2020)"#, r#"Young, S., 2020. The Slice Economy. <i>Pizza Weekly</i>, 5 June, 44(23), pp. 10-12."#),
            (r#"Conf1"#, r#"(Scott, 2017)"#, r#"Scott, I., 2017. <i>Ovens at Scale. </i>Milan, IPC, pp. 77-84."#),
            (r#"Rep1"#, r#"(Adams, 2016)"#, r#"Adams, Z., 2016. <i>Flour Supply in 2016, </i>Kansas City: GI Press."#),
            (
                r#"Web1"#,
                r#"(Hughes, 2021)"#,
                r#"Hughes, L., 2021. <i>Stretching Dough by Hand. </i>[Online] <br>Available at: <u>https://example.com/stretching</u><br>[Accessed 3 February 2022]."#,
            ),
        ],
    ),
    (
        "IEEE",
        [
            (r#"BkA1"#, r#"[1]"#, r#"A. Baker, The Art of Pizza, Naples: Forno Press, 2010."#),
            (r#"BkA3"#, r#"[3]"#, r#"J. Smith, M. A. Jones and R. Patel, Three Cheeses, London: Crust Books, 2012."#),
            (r#"BkCorp"#, r#"[7]"#, r#"World Pizza Association, Pizza Standards, Rome: WPA Press, 2016."#),
            (r#"BkNone"#, r#"[9]"#, r#"Anonymous Pies, Paris: Four, 2018."#),
            (
                r#"BkSec"#,
                r#"[16]"#,
                r#"P. Fisher, “Tomatoes,” in <i>The Garden Kitchen</i>, 3rd ed., vol. 2, G. Hall, Ed., Boston, Massachusetts: Harbor House, 2008, pp. 101-120."#,
            ),
            (
                r#"Jour1"#,
                r#"[17]"#,
                r#"D. Lee and S. Kim, “Crust Hydration and Bake Time,” <i>Journal of Baking Science, </i>vol. 12, no. 4, pp. 233-250, 14 March 2018."#,
            ),
            (r#"Per1"#, r#"[19]"#, r#"S. Young, “The Slice Economy,” <i>Pizza Weekly, </i>vol. 44, no. 23, pp. 10-12, 5 June 2020."#),
            (r#"Conf1"#, r#"[20]"#, r#"I. Scott, “Ovens at Scale,” in <i>International Pizza Conference</i>, Milan, 2017."#),
            (r#"Rep1"#, r#"[21]"#, r#"Z. Adams, “Flour Supply in 2016,” GI Press, Kansas City, 2016."#),
            (
                r#"Web1"#,
                r#"[22]"#,
                r#"L. Hughes, “Stretching Dough by Hand,” School Media, 9 January 2021. [Online]. Available: https://example.com/stretching. [Accessed 3 February 2022]."#,
            ),
        ],
    ),
    (
        "ISO 690 - First Element and Date",
        [
            (r#"BkA1"#, r#"(Baker, 2010)"#, r#"<b>Baker, Anna. 2010.</b> <i>The Art of Pizza. </i>Naples : Forno Press, 2010."#),
            (
                r#"BkA3"#,
                r#"(Smith, et al., 2012)"#,
                r#"<b>Smith, John, Jones, Mary Ann and Patel, Ravi. 2012.</b> <i>Three Cheeses. </i>London : Crust Books, 2012."#,
            ),
            (
                r#"BkCorp"#,
                r#"(World Pizza Association, 2016)"#,
                r#"<b>World Pizza Association. 2016.</b> <i>Pizza Standards. </i>Rome : WPA Press, 2016."#,
            ),
            (r#"BkNone"#, r#"(2018)"#, r#"<b>2018.</b> <i>Anonymous Pies. </i>Paris : Four, 2018."#),
            (
                r#"BkSec"#,
                r#"(Fisher, 2008)"#,
                r#"<b>Fisher, Paul. 2008.</b> Tomatoes. [book auth.] Emma Clark. [ed.] Grace Hall. [trans.] Owen Reed. <i>The Garden Kitchen. </i>3rd. Boston : Harbor House, 2008, Vol. 2, pp. 101-120."#,
            ),
            (
                r#"Jour1"#,
                r#"(Crust Hydration and Bake Time, 2018)"#,
                r#"<i>Crust Hydration and Bake Time. </i><b>Lee, Daniel and Kim, Sora. 2018.</b> [ed.] Lily Ward. 4, Seattle : Baking Society, 14 March 2018, Journal of Baking Science, Vol. 12, pp. 233-250. 1234-5678."#,
            ),
            (
                r#"Per1"#,
                r#"(Young, 2020)"#,
                r#"<b>Young, Sam. 2020.</b> The Slice Economy. [ed.] Ava King. <i>Pizza Weekly. </i>Late, 5 June 2020, Vol. 44, 23, pp. 10-12."#,
            ),
            (
                r#"Conf1"#,
                r#"(Ovens at Scale, 2017)"#,
                r#"<i>Ovens at Scale. </i><b>Scott, Ian. 2017.</b> [ed.] Nora Bell. Milan : IPC, 2017. International Pizza Conference. Vol. 1, pp. 77-84. 978-2-22-222222-2."#,
            ),
            (
                r#"Rep1"#,
                r#"(Adams, 2016)"#,
                r#"<b>Adams, Zoe. 2016.</b> <i>Flour Supply in 2016. </i>Department of Milling, Grain Institute. Kansas City : GI Press, 2016. pp. 1-40, Technical report. TR-16-01."#,
            ),
            (
                r#"Web1"#,
                r#"(Hughes, 2021)"#,
                r#"<b>Hughes, Leo. 2021.</b> Stretching Dough by Hand. <i>Pizza School. </i>[Online] 2, School Media, 9 January 2021. [Cited: 3 February 2022.] https://example.com/stretching. N/A."#,
            ),
        ],
    ),
    (
        "MLA",
        [
            (r#"BkA1"#, r#"(Baker)"#, r#"Baker, Anna. <i>The Art of Pizza</i>. Naples: Forno Press, 2010."#),
            (
                r#"BkA3"#,
                r#"(Smith, Jones and Patel, Three Cheeses)"#,
                r#"Smith, John, Mary Ann Jones and Ravi Patel. <i>Three Cheeses</i>. London: Crust Books, 2012."#,
            ),
            (r#"BkCorp"#, r#"(World Pizza Association)"#, r#"World Pizza Association. <i>Pizza Standards</i>. Rome: WPA Press, 2016."#),
            (r#"BkNone"#, r#"(Anonymous Pies)"#, r#"<i>Anonymous Pies</i>. Paris: Four, 2018."#),
            (
                r#"BkSec"#,
                r#"(Fisher)"#,
                r#"Fisher, Paul. “Tomatoes.” Clark, Emma. <i>The Garden Kitchen</i>. Ed. Grace Hall. Trans. Owen Reed. 3rd. Vol. 2. Boston: Harbor House, 2008. 3 vols. 101-120."#,
            ),
            (
                r#"Jour1"#,
                r#"(Lee and Kim)"#,
                r#"Lee, Daniel and Sora Kim. “Crust Hydration and Bake Time.” <i>Journal of Baking Science</i> 12.4 (2018): 233-250."#,
            ),
            (r#"Per1"#, r#"(Young)"#, r#"Young, Sam. “The Slice Economy.” <i>Pizza Weekly</i> 5 June 2020, Late ed.: 10-12."#),
            (
                r#"Conf1"#,
                r#"(Scott)"#,
                r#"Scott, Ian. “Ovens at Scale.” <i>International Pizza Conference</i>. Ed. Nora Bell. Milan: IPC, 2017. 77-84."#,
            ),
            (
                r#"Rep1"#,
                r#"(Adams)"#,
                r#"Adams, Zoe. <i>Flour Supply in 2016</i>. Technical report. Grain Institute. Kansas City: GI Press, 2016."#,
            ),
            (
                r#"Web1"#,
                r#"(Hughes)"#,
                r#"Hughes, Leo. <i>Stretching Dough by Hand</i>. Ed. Max Price. Vers. 2. 9 January 2021. Iris Ford. 3 February 2022. <https://example.com/stretching>."#,
            ),
        ],
    ),
    (
        "Turabian",
        [
            (r#"BkA1"#, r#"(Baker 2010)"#, r#"Baker, Anna. <i>The Art of Pizza.</i> Naples: Forno Press, 2010."#),
            (
                r#"BkA3"#,
                r#"(Smith, Jones and Patel, Three Cheeses 2012)"#,
                r#"Smith, John, Mary Ann Jones, and Ravi Patel. <i>Three Cheeses.</i> London: Crust Books, 2012."#,
            ),
            (
                r#"BkCorp"#,
                r#"(World Pizza Association 2016)"#,
                r#"World Pizza Association. <i>Pizza Standards.</i> Rome: WPA Press, 2016."#,
            ),
            (r#"BkNone"#, r#"(Anonymous Pies 2018)"#, r#"<i>Anonymous Pies.</i> Paris: Four, 2018."#),
            (
                r#"BkSec"#,
                r#"(Fisher 2008)"#,
                r#"Fisher, Paul. <i>Tomatoes.</i> Vol. 2, in <i>The Garden Kitchen</i>, by Emma Clark, edited by Grace Hall, translated by Owen Reed, 101-120. Boston, Massachusetts: Harbor House, 2008."#,
            ),
            (
                r#"Jour1"#,
                r#"(Lee and Kim 2018)"#,
                r#"Lee, Daniel, and Sora Kim. “Crust Hydration and Bake Time.” Edited by Lily Ward. <i>Journal of Baking Science</i> (Baking Society) 12, no. 4 (March 2018): 233-250."#,
            ),
            (r#"Per1"#, r#"(Young 2020)"#, r#"Young, Sam. “The Slice Economy.” <i>Pizza Weekly</i>, 5 June 2020, Late ed.: 10-12."#),
            (
                r#"Conf1"#,
                r#"(Scott 2017)"#,
                r#"Scott, Ian. “Ovens at Scale.” Edited by Nora Bell. <i>International Pizza Conference.</i> Milan: IPC, 2017. 77-84."#,
            ),
            (
                r#"Rep1"#,
                r#"(Adams 2016)"#,
                r#"Adams, Zoe. <i>Flour Supply in 2016.</i> Technical report, Department of Milling, Grain Institute, Kansas City: GI Press, 2016, 1-40."#,
            ),
            (
                r#"Web1"#,
                r#"(Hughes 2021)"#,
                r#"Hughes, Leo. <i>Stretching Dough by Hand.</i> Edited by Max Price. Vers. 2. Iris Ford. 9 January 2021. https://example.com/stretching (accessed February 3, 2022)."#,
            ),
        ],
    ),
];
