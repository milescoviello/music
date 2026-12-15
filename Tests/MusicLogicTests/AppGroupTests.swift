import Testing

@testable import SharedLogic

struct AppGroupTests {
    @Test func theGroupEveryProfileListsIsChosenOverTheFirst() {
        let app = ["group.example.app-only", "group.example.shared"]
        let widgets = ["group.example.shared", "group.example.widgets-only"]
        #expect(AppGroup.choose(from: [app, widgets]) == "group.example.shared")
        #expect(AppGroup.choose(from: [widgets, app]) == "group.example.shared")
    }

    @Test func withNoGroupInCommonTheProcessKeepsItsOwnFirst() {
        #expect(AppGroup.choose(from: [["group.example.a"], ["group.example.b"]]) == "group.example.a")
    }

    @Test func wildcardsAndEmptyProfilesAreNotChosen() {
        #expect(AppGroup.choose(from: [["group.*"], ["group.example.b"]]) == "group.example.b")
        #expect(AppGroup.choose(from: [[], []]) == nil)
        #expect(AppGroup.choose(from: []) == nil)
    }
}
