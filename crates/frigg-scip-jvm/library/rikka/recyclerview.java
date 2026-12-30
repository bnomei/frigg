package rikka.recyclerview;

abstract class BaseRecyclerViewAdapter<CP extends CreatorPool> extends androidx.recyclerview.widget.RecyclerView.Adapter<BaseViewHolder> {
    <T> T getItemAt(int position);
}
