using GameCult.Caching;
using MessagePack;
using GameCult.Thing.Contract.Authoring;

namespace GameCult.Thing.Contract.Tests;

public sealed class AuthoringInspectorTests
{
    public enum Faction
    {
        Guild = 0,
        [CultInspectorLabel("Crimson Pact")]
        Pact = 1,
    }

    [Flags]
    public enum ItemFlags
    {
        None = 0,
        Bound = 1,
        Quest = 2,
    }

    [Union(0, typeof(UnionArmA))]
    public abstract class EffectUnion
    {
        internal EffectUnion() { }
    }

    [MessagePackObject]
    public sealed class UnionArmA : EffectUnion
    {
        [Key(0)] public string Label { get; set; } = string.Empty;
    }

    [CultDocument("game.test.target", "game.test.target.v1")]
    [MessagePackObject]
    public sealed class TargetDoc
    {
        [Key(0)] public string Name { get; set; } = string.Empty;
    }

    [MessagePackObject]
    public sealed class NestedStats
    {
        [Key(0)] public int Attack { get; set; }
        [Key(1)]
        [CultInspectorLabel("Defense Power")]
        public int Defense { get; set; }
    }

    [MessagePackObject]
    public sealed class RecursiveNode
    {
        [Key(0)] public string Label { get; set; } = string.Empty;
        [Key(1)] public RecursiveNode? Next { get; set; }
    }

    [CultDocument("game.test.mutable", "game.test.mutable.v1")]
    [MessagePackObject]
    public sealed class MutableInspectorDoc
    {
        [Key(0)]
        [CultInspectorOrder(2)]
        [CultInspectorLabel("Hero Alias")]
        public string Name { get; set; } = string.Empty;

        [Key(1)]
        [CultInspectorHidden]
        public string HiddenSecret { get; set; } = string.Empty;

        [Key(2)]
        [CultInspectorOrder(0)]
        [CultInspectorRange(1, 100)]
        public int Power { get; set; }

        [Key(3)]
        [CultInspectorOrder(1)]
        [CultInspectorTextArea(3, 8)]
        public string Bio { get; set; } = string.Empty;

        [Key(4)]
        [CultInspectorReadOnly]
        public int LockedScore { get; set; }

        [Key(5)]
        [CultInspectorReadOnly]
        public bool ReadOnlyFlag { get; set; }

        [Key(6)] public Faction Faction { get; set; }
        [Key(7)] public NestedStats Stats { get; set; } = new();
    }

    [CultDocument("game.test.immutable", "game.test.immutable.v1")]
    [MessagePackObject]
    public sealed class ImmutableInspectorDoc
    {
        [Key(0)] public string Title { get; }
        [Key(1)] [CultInspectorReadOnly] public string FrozenTag { get; }
        [Key(2)] [CultInspectorRange(0, 50)] public int Rank { get; }
        [Key(3)] public bool Enabled { get; }

        public ImmutableInspectorDoc(string title, string frozenTag, int rank, bool enabled)
        {
            Title = title;
            FrozenTag = frozenTag;
            Rank = rank;
            Enabled = enabled;
        }
    }

    [CultDocument("game.test.complex", "game.test.complex.v1")]
    [MessagePackObject]
    public sealed class ComplexFallbackDoc
    {
        [Key(0)] public int[,] Matrix { get; set; } = new int[0, 0];
        [Key(1)] public List<string> Tags { get; set; } = new();
        [Key(2)] public Dictionary<string, int> Counts { get; set; } = new();
        [Key(3)] public CultRecordRef<TargetDoc> Target { get; set; }
        [Key(4)] public EffectUnion Effect { get; set; } = new UnionArmA();
        [Key(5)] public ItemFlags Flags { get; set; }
        [Key(6)] [CultInspectorReadOnly] public bool ReadOnlyFlag { get; set; }
        [Key(7)] public RecursiveNode Root { get; set; } = new();
        [Key(8)] public NestedStats Primary { get; set; } = new();
        [Key(9)] public NestedStats Secondary { get; set; } = new();
    }

    [Test]
    public void Inspect_LowersAttributesOrderingAndNestedKeyPositions()
    {
        InspectChange? lastChange = null;
        InspectorHandle? inspector = null;

        var surface = ProviderSurface.Define("game.insp", "mutable", 1, "Mutable Inspector", ui =>
        {
            var state = ui.State<MutableInspectorDoc>("doc");
            inspector = ui.Inspect(state, (_, change) =>
            {
                lastChange = change;
                return Reply.Complete();
            });
        });

        var root = (BoxNode)surface.Document.Root;
        // HiddenSecret is omitted -> 7 emitted children
        Assert.That(root.Children, Has.Length.EqualTo(7));

        // Order(0): Power -> SliderNode(1..100)
        var powerRow = (BoxNode)root.Children[0];
        Assert.That(((TextLiteral)((TextNode)powerRow.Children[0]).Content).Value, Is.EqualTo("Power"));
        var slider = (SliderNode)powerRow.Children[1];
        Assert.That((slider.Min, slider.Max), Is.EqualTo((1.0, 100.0)));

        // Order(1): Bio -> TextInputNode(Multiline == true)
        var bioRow = (BoxNode)root.Children[1];
        var bioInput = (TextInputNode)bioRow.Children[1];
        Assert.That(bioInput.Multiline, Is.True);

        // Order(2): Name -> Label "Hero Alias", TextInputNode(Multiline == false)
        var nameRow = (BoxNode)root.Children[2];
        Assert.That(((TextLiteral)((TextNode)nameRow.Children[0]).Content).Value, Is.EqualTo("Hero Alias"));
        var nameInput = (TextInputNode)nameRow.Children[1];
        Assert.That(nameInput.Multiline, Is.False);

        // Slot 4: LockedScore -> Readout (TextNode with NumberFormat)
        var lockedRow = (BoxNode)root.Children[3];
        var lockedVal = (TextNode)lockedRow.Children[1];
        Assert.That(((TextSourceBound)lockedVal.Content).Format, Is.TypeOf<NumberFormat>());

        // Slot 5: ReadOnlyFlag -> safe literal TextNode (never TextSourceBound)
        var roBoolNode = (TextNode)root.Children[4];
        Assert.That(roBoolNode.Content, Is.TypeOf<TextLiteral>());

        // Slot 6: Faction -> SelectNode
        var factionRow = (BoxNode)root.Children[5];
        Assert.That(factionRow.Children[1], Is.TypeOf<SelectNode>());

        // Slot 7: NestedStats -> section BoxNode with positional MemberIndex steps [MemberName("Stats"), MemberIndex(0/1)]
        var statsSection = (BoxNode)root.Children[6];
        Assert.That(((TextLiteral)((TextNode)statsSection.Children[0]).Content).Value, Is.EqualTo("Stats"));
        var attackRow = (BoxNode)statsSection.Children[1];
        var attackInput = (TextInputNode)attackRow.Children[1];
        var attackBind = (TextSourceBound)attackInput.Initial;
        Assert.That(attackBind.Member.Steps, Has.Length.EqualTo(2));
        Assert.That(((MemberName)attackBind.Member.Steps[0]).Name, Is.EqualTo("Stats"));
        Assert.That(((MemberIndex)attackBind.Member.Steps[1]).Index, Is.EqualTo(0));

        var defenseRow = (BoxNode)statsSection.Children[2];
        Assert.That(((TextLiteral)((TextNode)defenseRow.Children[0]).Content).Value, Is.EqualTo("Defense Power"));

        Assert.That(inspector!.Members.ContainsKey("HiddenSecret"), Is.False);

        // Dispatch live edit on nested Attack field
        var attackCmdId = ((CommandIdRef)attackInput.Submit).Id;
        var res = surface.HandleInvocation(new CommandInvocation(
            "inv-1",
            surface.Document.RecordKey,
            surface.Document.Version,
            attackCmdId,
            new RecordPayload("", Array.Empty<byte>()),
            new[] { new CapturedInput(attackInput.Common.Id, new NumberValue(42)) },
            "client",
            "2026-12-09T00:00:00Z",
            null,
            attackInput.Common.Id,
            Array.Empty<string>()));
        Assert.That(res.Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(lastChange, Is.Not.Null);
        Assert.That(lastChange!.MemberName, Is.EqualTo("Attack"));
        Assert.That(lastChange.Get<int>(), Is.EqualTo(42));
    }

    [Test]
    public void Inspect_ImmutablePoco_ReadOnlyByDefault_EditableWithOptIn()
    {
        var defaultSurface = ProviderSurface.Define("game.insp", "immutdef", 1, "Default", ui =>
        {
            var s = ui.State<ImmutableInspectorDoc>("doc");
            ui.Inspect(s);
        });

        var defRoot = (BoxNode)defaultSurface.Document.Root;
        // Title -> Readout, FrozenTag -> Readout, Rank -> Readout, Enabled -> safe literal TextNode (read-only bool)
        Assert.That(((BoxNode)defRoot.Children[0]).Children[1], Is.TypeOf<TextNode>());
        Assert.That(((BoxNode)defRoot.Children[1]).Children[1], Is.TypeOf<TextNode>());
        Assert.That(((BoxNode)defRoot.Children[2]).Children[1], Is.TypeOf<TextNode>());
        Assert.That(defRoot.Children[3], Is.TypeOf<TextNode>());
        Assert.That(((TextNode)defRoot.Children[3]).Content, Is.TypeOf<TextLiteral>());

        var optInSurface = ProviderSurface.Define("game.insp", "immutopt", 1, "OptIn", ui =>
        {
            var s = ui.State<ImmutableInspectorDoc>("doc");
            ui.Inspect(s, (_, _) => Reply.Complete(), includeGetOnlyEditable: true);
        });

        var optRoot = (BoxNode)optInSurface.Document.Root;
        // Title -> TextInputNode, FrozenTag ([CultInspectorReadOnly]) -> Readout TextNode, Rank -> SliderNode, Enabled -> ToggleNode
        Assert.That(((BoxNode)optRoot.Children[0]).Children[1], Is.TypeOf<TextInputNode>());
        Assert.That(((BoxNode)optRoot.Children[1]).Children[1], Is.TypeOf<TextNode>());
        Assert.That(((BoxNode)optRoot.Children[2]).Children[1], Is.TypeOf<SliderNode>());
        Assert.That(((BoxNode)optRoot.Children[3]).Children[1], Is.TypeOf<ToggleNode>());
    }

    [Test]
    public void Inspect_ComplexUnsupportedKindsAndCycles_EmitSafeReadOnlyPlaceholdersWithoutCrashing()
    {
        var surface = ProviderSurface.Define("game.insp", "complex", 1, "Complex", ui =>
        {
            var s = ui.State<ComplexFallbackDoc>("c");
            ui.Inspect(s);
        });

        var root = (BoxNode)surface.Document.Root;
        Assert.That(root.Children, Has.Length.EqualTo(10));

        // 0..6 are Matrix (Unsupported), Tags (List), Counts (Dictionary), Target (RecordRef), Effect (Union), Flags ([Flags]), ReadOnlyFlag (read-only Bool)
        for (var i = 0; i <= 6; i++)
        {
            var textNode = (TextNode)root.Children[i];
            Assert.That(textNode.Content, Is.TypeOf<TextLiteral>(), $"Child {i} must be a safe literal TextNode");
        }

        Assert.That(((TextLiteral)((TextNode)root.Children[0]).Content).Value, Does.Contain("Unsupported"));
        Assert.That(((TextLiteral)((TextNode)root.Children[1]).Content).Value, Does.Contain("List"));
        Assert.That(((TextLiteral)((TextNode)root.Children[2]).Content).Value, Does.Contain("Dictionary"));
        Assert.That(((TextLiteral)((TextNode)root.Children[3]).Content).Value, Does.Contain("RecordRef"));
        Assert.That(((TextLiteral)((TextNode)root.Children[4]).Content).Value, Does.Contain("Union"));
        Assert.That(((TextLiteral)((TextNode)root.Children[5]).Content).Value, Does.Contain("flags"));
        Assert.That(((TextLiteral)((TextNode)root.Children[6]).Content).Value, Does.Contain("read-only bool"));

        // 7: RecursiveNode expands Label and emits recursive placeholder for Next
        var recSection = (BoxNode)root.Children[7];
        Assert.That(recSection.Children, Has.Length.EqualTo(3)); // heading, Label row, Next placeholder
        var nextPlaceholder = (TextNode)recSection.Children[2];
        Assert.That(nextPlaceholder.Content, Is.TypeOf<TextLiteral>());
        Assert.That(((TextLiteral)nextPlaceholder.Content).Value, Does.Contain("recursive"));

        // 8 & 9: Sibling NestedStats both expand (visited set pops after Primary)
        Assert.That(((BoxNode)root.Children[8]).Children, Has.Length.EqualTo(3));
        Assert.That(((BoxNode)root.Children[9]).Children, Has.Length.EqualTo(3));
    }

    [Test]
    public void Inspect_RepeatItem_UsesMemberNameForRecordsSource_AndMemberIndexForCollectionMember()
    {
        var surface = ProviderSurface.Define("game.insp", "repeat", 1, "Repeat Inspect", ui =>
        {
            var docs = ui.Records<ImmutableInspectorDoc>("imm:");
            var parent = ui.State<AuthoringSurfaceAndDispatchTests.OrderDoc>("ord");
            ui.Column(col =>
            {
                col.Repeat(docs, d => d.Title, (rowUi, item) => rowUi.Inspect(item));
                col.Repeat(parent.Collection(o => o.Lines), l => l.LineId, (rowUi, item) => rowUi.Inspect(item));
            });
        });

        var root = (BoxNode)surface.Document.Root;
        var recordsInspect = (BoxNode)((RepeatNode)root.Children[0]).Template;
        var titleVal = (TextNode)((BoxNode)recordsInspect.Children[0]).Children[1];
        var titleBind = (TextSourceBound)titleVal.Content;
        Assert.That(titleBind.Source, Is.TypeOf<StateSourceItem>());
        Assert.That(titleBind.Member.Steps[0], Is.TypeOf<MemberName>());
        Assert.That(((MemberName)titleBind.Member.Steps[0]).Name, Is.EqualTo("Title"));

        var memberInspect = (BoxNode)((RepeatNode)root.Children[1]).Template;
        var lineIdVal = (TextNode)((BoxNode)memberInspect.Children[0]).Children[1];
        var lineIdBind = (TextSourceBound)lineIdVal.Content;
        Assert.That(lineIdBind.Source, Is.TypeOf<StateSourceItem>());
        Assert.That(lineIdBind.Member.Steps[0], Is.TypeOf<MemberIndex>());
        Assert.That(((MemberIndex)lineIdBind.Member.Steps[0]).Index, Is.EqualTo(0));
    }
}

public sealed class AuthoringInspectorExtraTests
{
    [CultDocument("game.test.empty", "game.test.empty.v1")]
    [MessagePackObject]
    public sealed class EmptyDoc
    {
    }

    [CultDocument("game.test.ro", "game.test.ro.v1")]
    [MessagePackObject]
    public sealed class ReadOnlyKindsDoc
    {
        [Key(0)] public string Name { get; }
        [Key(1)] public double Ratio { get; }
        [Key(2)] [CultInspectorRange(0.0f, 1.0f)] public float SliderFloat { get; set; }
        [Key(3)] public AuthoringInspectorTests.Faction Guild { get; }

        public ReadOnlyKindsDoc(string name, double ratio, float sliderFloat, AuthoringInspectorTests.Faction guild)
        {
            Name = name;
            Ratio = ratio;
            SliderFloat = sliderFloat;
            Guild = guild;
        }
    }

    [Test]
    public void Inspect_CoversFormMode_PrimitiveRepeatItem_ReadOnlyFloatAndEnum_AndEmptyDoc()
    {
        var surface = ProviderSurface.Define("game.insp", "extra", 1, "Extra", ui =>
        {
            var ro = ui.State<ReadOnlyKindsDoc>("ro");
            var empty = ui.State<EmptyDoc>("empty");
            var all = ui.State<AuthoringBindingAndWireTests.HeroProfile>("hero");

            ui.Column(col =>
            {
                // Form mode (onChange == null) with float Slider [CultInspectorRange], read-only float & enum
                col.Inspect(ro);
                // Empty/unsupported root doc
                col.Inspect(empty);
                // Primitive Repeat item Inspect
                col.Repeat(all.Collection(a => a.Tags), x => x, (rUi, item) => rUi.Inspect(item));
            });
        });

        var root = (BoxNode)surface.Document.Root;
        var roSection = (BoxNode)root.Children[0];
        // Name -> Readout TextNode, Ratio -> Readout TextNode with NumberFormat(2), SliderFloat -> SliderNode(step 0.01), Guild -> Readout TextNode with NumberFormat(0)
        var ratioVal = (TextNode)((BoxNode)roSection.Children[1]).Children[1];
        Assert.That(((NumberFormat)((TextSourceBound)ratioVal.Content).Format!).Precision, Is.EqualTo(2));
        var floatSlider = (SliderNode)((BoxNode)roSection.Children[2]).Children[1];
        Assert.That(floatSlider.Step, Is.EqualTo(0.01));
        Assert.That(((CommandIdRef)floatSlider.Commit).Id, Is.EqualTo("_thing.draft"));
        var guildVal = (TextNode)((BoxNode)roSection.Children[3]).Children[1];
        Assert.That(((NumberFormat)((TextSourceBound)guildVal.Content).Format!).Precision, Is.EqualTo(0));

        // Empty doc -> safe unsupported literal TextNode
        var emptySection = (BoxNode)root.Children[1];
        Assert.That(((TextNode)emptySection.Children[0]).Content, Is.TypeOf<TextLiteral>());

        // Primitive repeat item -> readout with empty MemberPath
        var repeatSection = (BoxNode)((RepeatNode)root.Children[2]).Template;
        var primVal = (TextNode)((BoxNode)repeatSection.Children[0]).Children[1];
        Assert.That(((TextSourceBound)primVal.Content).Member.Steps, Is.Empty);

        // ItemStateHandle Inspect with onChange: null must bind _thing.draft (kills line 2097 ternary mutant)
        var immItemSurface = ProviderSurface.Define("game.insp", "immitem", 1, "ImmItem", ui =>
        {
            var docs = ui.Records<AuthoringInspectorTests.MutableInspectorDoc>("m:");
            ui.Repeat(docs, d => d.Name, (rowUi, item) => rowUi.Inspect(item));
        });
        Assert.That(immItemSurface.Document.Commands.Any(c => c.Id == "_thing.draft"), Is.True);
    }

    [Test]
    public void Inspect_RepeatItemLiveOnChange_AndCamelCaseEdgeCases()
    {
        var edits = new List<string>();
        var surface = ProviderSurface.Define("game.insp", "itemlive", 1, "Item Live", ui =>
        {
            var docs = ui.Records<AuthoringInspectorTests.MutableInspectorDoc>("m:");
            ui.Repeat(docs, d => d.Name, (rowUi, item) =>
            {
                rowUi.Inspect(item, (_, change) =>
                {
                    edits.Add($"{change.MemberName}={change.Value}");
                    return Reply.Complete();
                });
            });
        });

        var repeat = (RepeatNode)surface.Document.Root;
        var box = (BoxNode)repeat.Template;
        var powerRow = (BoxNode)box.Children[0];
        var slider = (SliderNode)powerRow.Children[1];
        var cmdId = ((CommandIdRef)slider.Commit).Id;

        var res = surface.HandleInvocation(new CommandInvocation(
            "inv-i",
            surface.Document.RecordKey,
            surface.Document.Version,
            cmdId,
            new RecordPayload("", Array.Empty<byte>()),
            new[] { new CapturedInput(slider.Common.Id, new NumberValue(77)) },
            "c",
            "t",
            null,
            slider.Common.Id,
            new[] { "row-a" }));
        Assert.That(res.Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(edits, Is.EqualTo(new[] { "Power=77" }));
    }

    [CultDocument("game.test.selfrec", "game.test.selfrec.v1")]
    [MessagePackObject]
    public sealed class SelfRecursiveDoc
    {
        [Key(0)] public string Name { get; set; } = "";
        [Key(1)] public SelfRecursiveDoc? Self { get; set; }
    }

    [Test]
    public void Inspect_SelfRecursiveRootDoc_AndWireRegistration_AndPrecision()
    {
        InspectorHandle? mutHandle = null;
        var surface = ProviderSurface.Define("game.insp", "self", 1, "Self", ui =>
        {
            var self = ui.State<SelfRecursiveDoc>("self");
            var mut = ui.State<AuthoringInspectorTests.MutableInspectorDoc>("mut");
            ui.Column(c =>
            {
                c.Inspect(self);
                mutHandle = c.Inspect(mut);
            });
        });

        Assert.That(surface.Wire.Registry.AllDescriptors.Any(d => d.DocumentType == typeof(SelfRecursiveDoc)), Is.True);
        Assert.That(surface.Wire.Registry.AllDescriptors.Any(d => d.DocumentType == typeof(AuthoringInspectorTests.MutableInspectorDoc)), Is.True);

        var root = (BoxNode)surface.Document.Root;
        var selfBox = (BoxNode)root.Children[0];
        Assert.That(selfBox.Children, Has.Length.EqualTo(2));
        Assert.That(((TextLiteral)((TextNode)selfBox.Children[1]).Content).Value, Does.Contain("recursive"));

        var mutBox = (BoxNode)root.Children[1];
        var powerSlider = (SliderNode)((BoxNode)mutBox.Children[0]).Children[1];
        Assert.That(powerSlider.Step, Is.EqualTo(1.0));
        var lockedRow = (BoxNode)mutBox.Children[3];
        Assert.That(((TextNode)lockedRow.Children[0]).StyleToken, Is.EqualTo("body"));
        var lockedVal = (TextNode)lockedRow.Children[1];
        Assert.That(((NumberFormat)((TextSourceBound)lockedVal.Content).Format!).Precision, Is.EqualTo(0));
        var readOnlyBool = (TextNode)mutBox.Children[4];
        Assert.That(readOnlyBool.StyleToken, Is.EqualTo("thing.text.placeholder"));
        Assert.That(((TextNode)selfBox.Children[1]).StyleToken, Is.EqualTo("thing.text.placeholder"));
        Assert.Throws<InvalidOperationException>(() => mutHandle!.Members["Name"].Visible(false));
    }

    [Test]
    public void Inspect_MemberVisible_HidesEnclosingRow()
    {
        InspectorHandle? handle = null;
        var surface = ProviderSurface.Define("game.insp", "vis", 1, "Vis", ui =>
        {
            var mut = ui.State<AuthoringInspectorTests.MutableInspectorDoc>("mut");
            handle = ui.Inspect(mut);
            handle.Members["Name"].Visible(false);
        });

        var box = (BoxNode)surface.Document.Root;
        // Order: Power (0), Bio (1), Name (2)
        var nameRow = (BoxNode)box.Children[2];
        Assert.That(((BoolLiteral)nameRow.Common.Visible).Value, Is.False);
    }

    [CultDocument("game.test.decinsp", "game.test.decinsp.v1")]
    [MessagePackObject]
    public sealed class DecimalInspectorDoc
    {
        [Key(0)] public decimal Amount { get; set; }
        [Key(1)] [CultInspectorRange(0, 100)] public decimal RangedAmount { get; set; }
        [Key(2)] [CultInspectorReadOnly] public decimal FixedCost { get; set; }
    }

    [Test]
    public void Inspect_DecimalMembers_EmitUnformattedTextInputAndReadout_NeverSliderOrNumberFormat()
    {
        InspectChange? lastChange = null;
        var surface = ProviderSurface.Define("game.insp", "dec", 1, "Decimal Inspector", ui =>
        {
            var s = ui.State<DecimalInspectorDoc>("d");
            ui.Column(col =>
            {
                col.Inspect(s, (_, change) =>
                {
                    lastChange = change;
                    return Reply.Complete();
                });
                col.Inspect(s); // read-only / draft form mode
            });
        });

        var root = (BoxNode)surface.Document.Root;
        var liveBox = (BoxNode)root.Children[0];
        Assert.That(liveBox.Children, Has.Length.EqualTo(3));

        // Amount -> TextInputNode(InputKindNumber) with Initial Format == null
        var amountInput = (TextInputNode)((BoxNode)liveBox.Children[0]).Children[1];
        Assert.That(amountInput.InputKind, Is.TypeOf<InputKindNumber>());
        Assert.That(((TextSourceBound)amountInput.Initial).Format, Is.Null);

        // RangedAmount ([CultInspectorRange]) -> STILL TextInputNode(InputKindNumber, Format == null), NEVER SliderNode
        var rangedInput = (TextInputNode)((BoxNode)liveBox.Children[1]).Children[1];
        Assert.That(rangedInput.InputKind, Is.TypeOf<InputKindNumber>());
        Assert.That(((TextSourceBound)rangedInput.Initial).Format, Is.Null);

        // FixedCost ([CultInspectorReadOnly]) -> TextNode readout with Format == null
        var costText = (TextNode)((BoxNode)liveBox.Children[2]).Children[1];
        Assert.That(((TextSourceBound)costText.Content).Format, Is.Null);

        // Dispatch live edit on RangedAmount
        var cmdId = ((CommandIdRef)rangedInput.Submit).Id;
        var res = surface.HandleInvocation(new CommandInvocation(
            "inv-dec",
            surface.Document.RecordKey,
            surface.Document.Version,
            cmdId,
            new RecordPayload("", Array.Empty<byte>()),
            new[] { new CapturedInput(rangedInput.Common.Id, new NumberValue(42.75)) },
            "c", "t", null, rangedInput.Common.Id, Array.Empty<string>()));
        Assert.That(res.Outcome, Is.TypeOf<CompletedOutcome>());
        Assert.That(lastChange, Is.Not.Null);
        Assert.That(lastChange!.MemberName, Is.EqualTo("RangedAmount"));
        Assert.That(lastChange.Get<decimal>(), Is.EqualTo(42.75m));

        // Form mode (draft) also binds TextInputNode(InputKindNumber, Format == null)
        var formBox = (BoxNode)root.Children[1];
        var formAmount = (TextInputNode)((BoxNode)formBox.Children[0]).Children[1];
        Assert.That(formAmount.InputKind, Is.TypeOf<InputKindNumber>());
        Assert.That(((TextSourceBound)formAmount.Initial).Format, Is.Null);
        Assert.That(((CommandIdRef)formAmount.Submit).Id, Is.EqualTo("_thing.draft"));
    }
}
